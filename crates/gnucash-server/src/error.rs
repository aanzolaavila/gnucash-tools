//! Traducción única de errores de dominio a `tonic::Status`.
use gnucash::{BackendErrorKind, Error};
use tonic::{Code, Status};

pub fn to_status(e: Error) -> Status {
    let code = match &e {
        Error::InvalidArgument(_) => Code::InvalidArgument,
        Error::NotFound(_) => Code::NotFound,
        Error::AlreadyExists(_) => Code::AlreadyExists,
        Error::FailedPrecondition(_) => Code::FailedPrecondition,
        Error::Backend { kind, .. } => match kind {
            BackendErrorKind::Locked
            | BackendErrorKind::NotFound
            | BackendErrorKind::ReadOnly
            | BackendErrorKind::StoreExists => Code::FailedPrecondition,
            BackendErrorKind::Other => Code::Unavailable,
        },
        Error::Unavailable(_) => Code::Unavailable,
    };
    Status::new(code, e.to_string())
}

/// Antepone el nombre del campo a los errores de validación.
pub fn at(field: &str) -> impl Fn(Error) -> Error + '_ {
    move |e| match e {
        Error::InvalidArgument(m) => Error::InvalidArgument(format!("{field}: {m}")),
        Error::FailedPrecondition(m) => Error::FailedPrecondition(format!("{field}: {m}")),
        Error::NotFound(m) => Error::NotFound(format!("{field}: {m}")),
        other => other,
    }
}
