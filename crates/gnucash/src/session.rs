//! Ciclo de vida de la `QofSession`. Solo existe en el hilo del motor.
use std::ffi::CString;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::backup::SessionBackup;
use crate::error::{BackendErrorKind, Error, Result};
use crate::events;
use crate::ffi;

/// Cómo se mantiene abierto el libro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMode {
    /// Abierto (y bloqueado) durante toda la vida del motor.
    Persistent,
    /// Abierto y cerrado en cada operación; las lecturas no toman el lock.
    PerRequest,
}

#[derive(Debug)]
pub(crate) struct BookSession {
    uri: CString,
    /// URI sin credenciales, para logs.
    log_uri: String,
    is_sql: bool,
    mode: SessionMode,
    read_only: bool,
    create_if_missing: bool,
    session: Option<NonNull<sys::QofSession>>,
    opened_read_only: bool,
    backup: SessionBackup,
}

impl BookSession {
    pub(crate) fn new(uri: &str, mode: SessionMode, read_only: bool, create: bool) -> Result<Self> {
        let is_sql = ["sqlite3://", "mysql://", "postgres://"]
            .iter()
            .any(|p| uri.starts_with(p));
        Ok(Self {
            uri: ffi::cstring("uri", uri)?,
            log_uri: crate::engine::redact_uri(uri),
            is_sql,
            mode,
            read_only,
            create_if_missing: create,
            session: None,
            opened_read_only: false,
            backup: SessionBackup::new(uri),
        })
    }

    pub(crate) fn mode(&self) -> SessionMode {
        self.mode
    }

    pub(crate) fn backup(&self) -> &SessionBackup {
        &self.backup
    }

    /// Libro de la sesión abierta. Llamar solo después de `open`.
    pub(crate) fn book(&self) -> NonNull<sys::QofBook> {
        let s = self.session.expect("session not open");
        // SAFETY: la sesión está viva; toda sesión tiene libro.
        NonNull::new(unsafe { sys::qof_session_get_book(s.as_ptr()) })
            .expect("session without book")
    }

    fn take_error(&mut self, context: &str) -> Result<()> {
        let Some(s) = self.session else { return Ok(()) };
        // SAFETY: sesión viva.
        let err = unsafe { sys::qof_session_get_error(s.as_ptr()) };
        if err == sys::ERR_BACKEND_NO_ERR {
            return Ok(());
        }
        // SAFETY: sesión viva; el mensaje se copia antes de limpiar el error.
        let msg = unsafe { ffi::copy_str(sys::qof_session_get_error_message(s.as_ptr())) };
        // SAFETY: sesión viva.
        unsafe { sys::qof_session_pop_error(s.as_ptr()) };
        let err = Error::backend(context, err as i32, msg);
        tracing::debug!(error = %err, "backend error");
        Err(err)
    }

    fn begin(&mut self, mode: sys::SessionOpenMode) -> Result<()> {
        // SAFETY: qof_book_new crea un libro cuyo dueño pasa a ser la sesión.
        let raw = unsafe { sys::qof_session_new(sys::qof_book_new()) };
        let s =
            NonNull::new(raw).ok_or_else(|| Error::Unavailable("qof_session_new failed".into()))?;
        // SAFETY: sesión recién creada y URI válida.
        unsafe { sys::qof_session_begin(s.as_ptr(), self.uri.as_ptr(), mode) };
        self.session = Some(s);
        if let Err(e) = self.take_error("cannot open book") {
            self.close();
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn open(&mut self, for_write: bool) -> Result<()> {
        if for_write && self.read_only {
            return Err(Error::precondition("engine was started read-only"));
        }
        if self.session.is_some() && (!for_write || !self.opened_read_only) {
            return Ok(());
        }
        self.close();

        // En per-request las lecturas no toman el lock (funcionan con la GUI abierta).
        let ro = self.read_only || (self.mode == SessionMode::PerRequest && !for_write);
        let start = std::time::Instant::now();
        tracing::debug!(uri = %self.log_uri, read_only = ro, lock = !ro, "opening book");
        let mode = if ro {
            sys::SessionOpenMode::SESSION_READ_ONLY
        } else {
            sys::SessionOpenMode::SESSION_NORMAL_OPEN
        };
        match self.begin(mode) {
            Ok(()) => {}
            Err(Error::Backend {
                kind: BackendErrorKind::NotFound,
                ..
            }) if self.create_if_missing && !ro => {
                tracing::info!(uri = %self.log_uri, "book not found: creating it");
                return self.create();
            }
            Err(e) => return Err(e),
        }
        let s = self.session.expect("begun");
        // SAFETY: sesión iniciada correctamente.
        unsafe { sys::qof_session_load(s.as_ptr(), None) };
        if let Err(e) = self.take_error("loading book") {
            self.close();
            return Err(e);
        }
        self.opened_read_only = ro;
        self.backup.arm(true);
        events::publish_book(Some(self.book())); // ya cargado
        tracing::debug!(elapsed = ?start.elapsed(), "book loaded");
        Ok(())
    }

    /// Crea un libro nuevo y sigue usando esa sesión. Hallazgo (ADR 0001):
    /// `save` no hace nada si el libro está vacío o limpio, y entonces el
    /// backend nunca se engancha y los commits se pierden en silencio. Por eso
    /// se crea la raíz y se marca sucio antes de guardar; reabrir pierde el lock.
    fn create(&mut self) -> Result<()> {
        self.begin(sys::SessionOpenMode::SESSION_NEW_STORE)?;
        let s = self.session.expect("begun");
        let book = self.book();
        // SAFETY: sesión y libro vivos en este hilo.
        unsafe {
            sys::gnc_book_get_root_account(book.as_ptr());
            sys::qof_book_mark_session_dirty(book.as_ptr());
            sys::qof_session_save(s.as_ptr(), None);
        }
        if let Err(e) = self.take_error("creating new book") {
            self.close();
            return Err(e);
        }
        self.opened_read_only = false;
        self.backup.arm(false);
        events::publish_book(Some(book));
        tracing::info!(uri = %self.log_uri, "new book created");
        Ok(())
    }

    /// Verifica errores de commit y persiste (en XML hay que guardar el archivo).
    pub(crate) fn flush(&mut self) -> Result<()> {
        self.take_error("committing changes")?;
        if !self.is_sql {
            self.save_xml()?;
            tracing::debug!("book saved");
        } else {
            tracing::debug!("changes committed to the database");
        }
        Ok(())
    }

    /// Guarda un libro XML. Hallazgo: antes de escribir, el backend hace una
    /// copia `<libro>.<AAAAMMDDhhmmss>.gnucash` con resolución de segundos; si
    /// ya existe (otro `save` en el mismo segundo) el save falla con
    /// `ERR_FILEIO_BACKUP_ERROR` sin haber tocado el archivo. Se reintenta una
    /// vez al empezar el segundo siguiente.
    fn save_xml(&mut self) -> Result<()> {
        let Some(s) = self.session else { return Ok(()) };
        // SAFETY: sesión viva.
        unsafe { sys::qof_session_save(s.as_ptr(), None) };
        // SAFETY: sesión viva.
        if unsafe { sys::qof_session_get_error(s.as_ptr()) } == sys::ERR_FILEIO_BACKUP_ERROR {
            // SAFETY: sesión viva; se descarta el error que se va a reintentar.
            unsafe { sys::qof_session_pop_error(s.as_ptr()) };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let wait = std::time::Duration::from_secs(1)
                .saturating_sub(std::time::Duration::from_nanos(now.subsec_nanos().into()));
            tracing::debug!(?wait, "backup name taken in this second: retrying the save");
            std::thread::sleep(wait + std::time::Duration::from_millis(10));
            // SAFETY: sesión viva.
            unsafe { sys::qof_session_save(s.as_ptr(), None) };
        }
        self.take_error("saving book")
    }

    /// Cierra la sesión y libera el lock del libro.
    pub(crate) fn close(&mut self) {
        if let Some(s) = self.session.take() {
            events::publish_book(None); // destruir la copia en memoria no es un cambio
            // SAFETY: sesión viva; tras destroy no se vuelve a usar.
            unsafe {
                sys::qof_session_end(s.as_ptr());
                sys::qof_session_destroy(s.as_ptr());
            }
            tracing::debug!(lock_released = !self.opened_read_only, "book closed");
        }
    }
}

impl Drop for BookSession {
    fn drop(&mut self) {
        self.close();
    }
}
