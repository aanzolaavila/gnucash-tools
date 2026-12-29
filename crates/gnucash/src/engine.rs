//! El motor de GnuCash no es thread-safe y usa estado global: un único hilo
//! dedicado es dueño de él. Desde fuera solo se le envían closures `Send` y se
//! reciben resultados `Send`; los objetos del motor (`!Send`) nunca salen.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use gnucash_sys as sys;

use crate::book::{Book, ReadOnly, Writable};
use crate::error::{Error, Result};
use crate::events::{self, EngineEvent, Registration};
use crate::ffi;
use crate::session::{BookSession, SessionMode};

/// Configuración del motor.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// `sqlite3:///ruta`, `xml:///ruta`, `postgres://…`, `mysql://…`
    pub uri: String,
    pub mode: SessionMode,
    pub read_only: bool,
    pub create_if_missing: bool,
    /// Preferencia de la GUI (no vive en el libro). Por defecto `:`.
    pub account_separator: String,
}

impl EngineConfig {
    pub fn new(uri: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            mode: SessionMode::Persistent,
            read_only: false,
            create_if_missing: false,
            account_separator: ":".into(),
        }
    }

    /// URI sin credenciales, apta para logs y respuestas.
    pub fn public_uri(&self) -> String {
        redact_uri(&self.uri)
    }
}

pub(crate) fn redact_uri(uri: &str) -> String {
    match (uri.find("://"), uri.rfind('@')) {
        (Some(s), Some(at)) if at > s => format!("{}***{}", &uri[..s + 3], &uri[at..]),
        _ => uri.to_owned(),
    }
}

type Job = Box<dyn FnOnce(&mut EngineCtx) + Send>;

/// Handle al hilo del motor. Es `Send + Sync`: se comparte entre tareas.
#[derive(Debug)]
pub struct Engine {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    config: EngineConfig,
    version: String,
    events: tokio::sync::broadcast::Sender<EngineEvent>,
}

static STARTED: AtomicBool = AtomicBool::new(false);

impl Engine {
    /// Arranca el hilo del motor. Solo puede haber uno por proceso, porque
    /// `qof_init` y el registro de objetos son globales.
    pub fn start(config: EngineConfig) -> Result<Self> {
        if config.account_separator.is_empty() {
            return Err(Error::invalid("account separator must not be empty"));
        }
        let sep = ffi::cstring("account_separator", &config.account_separator)?;
        ffi::cstring("uri", &config.uri)?; // validar antes de arrancar el hilo
        let (uri, mode, create) = (config.uri.clone(), config.mode, config.create_if_missing);
        if STARTED.swap(true, Ordering::SeqCst) {
            return Err(Error::Unavailable(
                "the GnuCash engine can only be started once per process".into(),
            ));
        }

        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String>>();
        let read_only = config.read_only;
        let (events_tx, _) = tokio::sync::broadcast::channel(events::CAPACITY);
        let thread_events = events_tx.clone();
        let thread = std::thread::Builder::new()
            .name("gnucash-engine".into())
            .spawn(move || {
                // La sesión (`!Send`) nace y muere en este hilo.
                let mut session = BookSession::new(&uri, mode, read_only, create)
                    .expect("uri validated before spawning");
                // SAFETY: inicialización global, una sola vez, en este hilo.
                let version = unsafe {
                    sys::qof_log_init();
                    sys::qof_init();
                    let mut no_args: [*mut std::ffi::c_char; 1] = [std::ptr::null_mut()];
                    sys::gnc_engine_init(0, no_args.as_mut_ptr());
                    sys::gnc_set_account_separator(sep.as_ptr());
                    ffi::copy_str(sys::gnc_version())
                };
                tracing::debug!(gnucash = %version, ?mode, read_only, "engine initialized");
                let registration = Registration::register(thread_events);
                // Modo persistente: abrir ya, para fallar rápido si está bloqueado.
                let opened = match session.mode() {
                    SessionMode::Persistent => session.open(!read_only),
                    SessionMode::PerRequest => Ok(()),
                };
                let failed = opened.is_err();
                let _ = ready_tx.send(opened.map(|()| version));
                if !failed {
                    let mut ctx = EngineCtx { session };
                    for job in jobs_rx {
                        job(&mut ctx);
                    }
                    ctx.session.close(); // libera el lock antes de apagar el motor
                }
                registration.unregister();
                tracing::debug!("engine shut down");
                // SAFETY: ya no queda ninguna sesión ni objeto del motor vivo.
                unsafe { sys::gnc_engine_shutdown() };
            })
            .map_err(|e| Error::Unavailable(format!("cannot spawn engine thread: {e}")))?;

        let version = ready_rx
            .recv()
            .map_err(|_| Error::Unavailable("engine thread died during startup".into()))?;
        match version {
            Ok(version) => Ok(Self {
                jobs: Some(jobs_tx),
                thread: Some(thread),
                config,
                version,
                events: events_tx,
            }),
            Err(e) => {
                let _ = thread.join();
                Err(e)
            }
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Suscribe a los eventos del motor (create/modify/destroy/add/remove)
    /// desde este momento. Un suscriptor que se atrasa más de
    /// 1024 eventos recibe `RecvError::Lagged` y pierde los más viejos. El
    /// canal se cierra cuando el motor se apaga.
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    /// Versión de libgnucash enlazada.
    pub fn gnucash_version(&self) -> &str {
        &self.version
    }

    fn submit<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut EngineCtx) -> Result<R> + Send + 'static,
        reply: tokio::sync::oneshot::Sender<Result<R>>,
    ) -> Result<()> {
        // El span de la petición acompaña al job hasta el hilo del motor: los
        // eventos de la sesión quedan dentro de la traza de la RPC.
        let span = tracing::Span::current();
        let queued = Instant::now();
        let job: Job = Box::new(move |ctx| {
            let _entered = span.enter();
            tracing::debug!(queued = ?queued.elapsed(), "engine job started");
            let _ = reply.send(f(ctx));
        });
        self.jobs
            .as_ref()
            .and_then(|j| j.send(job).ok())
            .ok_or_else(|| Error::Unavailable("engine thread is not running".into()))
    }

    /// Ejecuta `f` en el hilo del motor y espera el resultado (bloqueante).
    pub fn run<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut EngineCtx) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.submit(f, tx)?;
        rx.blocking_recv()
            .map_err(|_| Error::Unavailable("engine dropped the job".into()))?
    }

    /// Igual que [`Engine::run`] pero sin bloquear el ejecutor async.
    pub async fn run_async<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut EngineCtx) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.submit(f, tx)?;
        rx.await
            .map_err(|_| Error::Unavailable("engine dropped the job".into()))?
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        drop(self.jobs.take()); // termina el bucle del hilo
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Acceso al libro dentro del hilo del motor. Es `!Send`: no puede salir de él.
#[derive(Debug)]
pub struct EngineCtx {
    session: BookSession,
}

impl EngineCtx {
    /// Lectura. El libro solo vive dentro de `f` (lifetime de rango superior),
    /// así que ningún handle puede escapar en el resultado.
    pub fn read<R>(
        &mut self,
        f: impl for<'s> FnOnce(&Book<'s, ReadOnly>) -> Result<R>,
    ) -> Result<R> {
        self.session.open(false)?;
        // SAFETY: el libro pertenece a la sesión abierta y solo se usa en `f`.
        let book =
            unsafe { Book::<ReadOnly>::from_raw(self.session.book(), self.session.backup()) };
        let r = f(&book);
        self.finish();
        r
    }

    /// Escritura. Si `f` tiene éxito, se verifican errores del backend y se
    /// persiste. Las operaciones destructivas piden `&mut Book`.
    pub fn write<R>(
        &mut self,
        f: impl for<'s> FnOnce(&mut Book<'s, Writable>) -> Result<R>,
    ) -> Result<R> {
        self.session.open(true)?;
        let r = {
            // SAFETY: el libro pertenece a la sesión abierta y solo se usa en `f`.
            let mut book =
                unsafe { Book::<Writable>::from_raw(self.session.book(), self.session.backup()) };
            f(&mut book)
        };
        let r = r.and_then(|r| self.session.flush().map(|()| r));
        self.finish();
        r
    }

    fn finish(&mut self) {
        if self.session.mode() == SessionMode::PerRequest {
            self.session.close();
        }
    }
}
