use std::fmt;

/// Resultado de toda operación del wrapper.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Errores de dominio. Cada variante corresponde a una clase de fallo que el
/// llamador trata distinto (el servidor las traduce 1:1 a códigos gRPC).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// El dato de entrada viola una regla (descuadre, precisión, fecha…).
    #[error("{0}")]
    InvalidArgument(String),
    /// La entidad referida no existe.
    #[error("{0}")]
    NotFound(String),
    /// Ya existe una entidad equivalente (p. ej. cuenta hermana con el mismo nombre).
    #[error("{0}")]
    AlreadyExists(String),
    /// La operación es válida pero el estado actual no la permite
    /// (libro bloqueado, solo lectura, cuenta placeholder, conciliado…).
    #[error("{0}")]
    FailedPrecondition(String),
    /// Error del backend de almacenamiento (SQLite, XML, …).
    #[error("{context}: backend error {code} ({kind}){}", fmt_msg(.message))]
    Backend {
        context: String,
        code: i32,
        kind: BackendErrorKind,
        message: String,
    },
    /// El motor no está disponible (hilo terminado, ya inicializado, …).
    #[error("{0}")]
    Unavailable(String),
}

fn fmt_msg(m: &str) -> String {
    if m.is_empty() {
        String::new()
    } else {
        format!(": {m}")
    }
}

/// Clasificación de `QofBackendError` relevante para el llamador.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendErrorKind {
    /// Otro proceso (la GUI u otro servidor) tiene el lock del libro.
    Locked,
    /// El archivo o la base de datos no existe.
    NotFound,
    /// No se puede escribir en el almacenamiento.
    ReadOnly,
    /// Ya existe un almacenamiento en esa URI.
    StoreExists,
    Other,
}

impl fmt::Display for BackendErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Locked => "book is locked: is GnuCash or another server using it?",
            Self::NotFound => "store not found",
            Self::ReadOnly => "store is read-only",
            Self::StoreExists => "store already exists",
            Self::Other => "backend failure",
        })
    }
}

impl Error {
    pub(crate) fn invalid(m: impl Into<String>) -> Self {
        Self::InvalidArgument(m.into())
    }
    pub(crate) fn not_found(m: impl Into<String>) -> Self {
        Self::NotFound(m.into())
    }
    pub(crate) fn precondition(m: impl Into<String>) -> Self {
        Self::FailedPrecondition(m.into())
    }

    /// Antepone `prefix` al mensaje (p. ej. `transactions[2]`), conservando la clase.
    pub fn context(self, prefix: &str) -> Self {
        match self {
            Self::InvalidArgument(m) => Self::InvalidArgument(format!("{prefix}: {m}")),
            Self::NotFound(m) => Self::NotFound(format!("{prefix}: {m}")),
            Self::AlreadyExists(m) => Self::AlreadyExists(format!("{prefix}: {m}")),
            Self::FailedPrecondition(m) => Self::FailedPrecondition(format!("{prefix}: {m}")),
            Self::Unavailable(m) => Self::Unavailable(format!("{prefix}: {m}")),
            Self::Backend {
                context,
                code,
                kind,
                message,
            } => Self::Backend {
                context: format!("{prefix}: {context}"),
                code,
                kind,
                message,
            },
        }
    }

    pub(crate) fn backend(context: &str, code: i32, message: String) -> Self {
        use gnucash_sys as sys;
        let kind = match code as u32 {
            sys::ERR_BACKEND_LOCKED => BackendErrorKind::Locked,
            sys::ERR_FILEIO_FILE_NOT_FOUND | sys::ERR_BACKEND_NO_SUCH_DB => {
                BackendErrorKind::NotFound
            }
            sys::ERR_BACKEND_READONLY => BackendErrorKind::ReadOnly,
            sys::ERR_BACKEND_STORE_EXISTS => BackendErrorKind::StoreExists,
            _ => BackendErrorKind::Other,
        };
        Self::Backend {
            context: context.into(),
            code,
            kind,
            message,
        }
    }
}
