//! Eventos del motor (`qofevent.h`): un handler registrado en el hilo del
//! motor copia cada evento a un canal `broadcast` que cualquier hilo puede
//! escuchar con [`Engine::subscribe`](crate::Engine::subscribe).
use std::cell::Cell;
use std::ffi::c_void;
use std::fmt;

use gnucash_sys as sys;
use tokio::sync::broadcast;

use crate::ffi;
use crate::types::Guid;

/// Eventos en cola por suscriptor antes de que uno lento empiece a perderlos.
pub(crate) const CAPACITY: usize = 1024;

/// Tipo de evento. `QOF_MAKE_EVENT(n)` es `1 << n`; bindgen no evalúa la macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    Create,
    Modify,
    Destroy,
    Add,
    Remove,
}

impl EventKind {
    fn from_raw(id: sys::QofEventId) -> Option<Self> {
        Some(match id {
            0x01 => Self::Create,
            0x02 => Self::Modify,
            0x04 => Self::Destroy,
            0x08 => Self::Add,
            0x10 => Self::Remove,
            _ => return None, // eventos propios de la GUI u otros módulos
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Modify => "modify",
            Self::Destroy => "destroy",
            Self::Add => "add",
            Self::Remove => "remove",
        }
    }
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Un evento del motor, copiado: no guarda punteros al objeto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineEvent {
    /// `e_type` de la instancia: `"Trans"`, `"Account"`, `"Split"`, `"Price"`…
    pub entity_type: String,
    pub guid: Guid,
    pub kind: EventKind,
}

thread_local! {
    /// `true` mientras el hilo del motor abre o cierra el libro.
    static MUTED: Cell<bool> = const { Cell::new(false) };
}

/// Mientras vive, los eventos de este hilo no se publican. Cargar o destruir un
/// libro emite uno o más eventos por objeto (en `per-request`, en cada
/// operación) que no son cambios. No se usa `qof_event_suspend` porque
/// también dejaría sin eventos a los handlers internos del motor.
#[must_use]
pub(crate) struct Mute {
    previous: bool,
}

impl Mute {
    pub(crate) fn new() -> Self {
        Self {
            previous: MUTED.replace(true),
        }
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        MUTED.set(self.previous);
    }
}

/// Handler registrado: vive en el hilo del motor de `register` a `unregister`.
pub(crate) struct Registration {
    id: i32,
    sender: *mut broadcast::Sender<EngineEvent>,
}

unsafe extern "C" fn handler(
    inst: *mut sys::QofInstance,
    id: sys::QofEventId,
    user_data: *mut c_void,
    _event_data: *mut c_void,
) {
    let Some(kind) = EventKind::from_raw(id) else {
        return;
    };
    if inst.is_null() || MUTED.get() {
        return;
    }
    // SAFETY: el motor llama al handler en su hilo con una instancia viva;
    // `e_type` es una cadena estática del registro de objetos y el GUID se
    // copia. `user_data` es el `Sender` de `register`, vivo hasta `unregister`.
    unsafe {
        let entity_type = ffi::copy_str((*inst).e_type);
        if entity_type.is_empty() {
            return;
        }
        let guid = Guid::from_sys(sys::qof_instance_get_guid(inst.cast()));
        let sender = &*user_data.cast::<broadcast::Sender<EngineEvent>>();
        // Sin suscriptores, `send` falla: es lo esperado.
        let _ = sender.send(EngineEvent {
            entity_type,
            guid,
            kind,
        });
    }
}

impl Registration {
    /// Registra el handler. Debe llamarse en el hilo del motor tras `qof_init`.
    pub(crate) fn register(sender: broadcast::Sender<EngineEvent>) -> Self {
        let sender = Box::into_raw(Box::new(sender));
        // SAFETY: motor inicializado en este hilo; `sender` vive hasta `unregister`.
        let id = unsafe { sys::qof_event_register_handler(Some(handler), sender.cast()) };
        Self { id, sender }
    }

    /// Quita el handler y libera el `Sender` (cierra los streams abiertos).
    pub(crate) fn unregister(self) {
        // SAFETY: mismo hilo; tras quitar el handler nadie más usa `sender`,
        // que se creó con `Box::into_raw` y se libera una sola vez.
        unsafe {
            sys::qof_event_unregister_handler(self.id);
            drop(Box::from_raw(self.sender));
        }
    }
}
