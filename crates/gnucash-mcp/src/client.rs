//! Conexión con el daemon y traducción de sus errores.
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use tonic::transport::{Channel, Endpoint};
use tonic::{Code, ConnectError, Request, Status};

use crate::events::EventHub;

/// Canal que se conecta con la primera llamada y se reconecta solo.
///
/// Reconectar no es reintentar: una petición enviada nunca se repite.
pub fn channel(addr: &str) -> Result<Channel, tonic::transport::Error> {
    Ok(Endpoint::from_shared(addr.to_owned())?
        .connect_timeout(Duration::from_secs(5))
        // Detecta un daemon que desapareció sin cerrar la conexión, sobre todo
        // en el stream de eventos.
        .http2_keep_alive_interval(Duration::from_secs(30))
        .keep_alive_timeout(Duration::from_secs(10))
        .connect_lazy())
}

/// Lo que necesita una tool para atender una llamada.
#[derive(Debug, Clone)]
pub struct Call {
    pub channel: Channel,
    pub events: Arc<EventHub>,
    /// Contexto de traza W3C de la petición MCP.
    pub traceparent: Option<String>,
    pub tracestate: Option<String>,
}

impl Call {
    /// Petición gRPC que continúa la traza de la petición MCP.
    pub fn request<T>(&self, message: T) -> Request<T> {
        let mut req = Request::new(message);
        // Un `tracestate` sin `traceparent` no significa nada.
        if let Some(parent) = self.traceparent.as_deref().and_then(|v| v.parse().ok()) {
            req.metadata_mut().insert("traceparent", parent);
            if let Some(state) = self.tracestate.as_deref().and_then(|v| v.parse().ok()) {
                req.metadata_mut().insert("tracestate", state);
            }
        }
        req
    }
}

/// Error de una tool, que el modelo recibe como resultado con `isError`.
#[derive(Debug)]
pub enum Failure {
    /// Los argumentos no se pudieron traducir; no se llamó al daemon.
    Invalid(String),
    /// La tool existe, pero este proceso no permite escribir.
    WritesDisabled,
    Rpc(Status),
}

impl From<Status> for Failure {
    fn from(s: Status) -> Self {
        Self::Rpc(s)
    }
}

/// Qué hace una tool con el libro; decide el consejo tras un fallo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Read,
    Write,
    /// Escribe, pero repetirla con la misma `idempotency_key` no duplica.
    KeyedWrite,
}

impl Failure {
    pub fn code(&self) -> Code {
        match self {
            Self::Invalid(_) => Code::InvalidArgument,
            Self::WritesDisabled => Code::PermissionDenied,
            Self::Rpc(s) => s.code(),
        }
    }

    /// `true` si una escritura que falló así pudo haberse aplicado.
    fn outcome_unknown(&self) -> bool {
        let Self::Rpc(status) = self else {
            return false;
        };
        // Con estos códigos el daemon rechazó la petición.
        let rejected = matches!(
            status.code(),
            Code::InvalidArgument
                | Code::NotFound
                | Code::AlreadyExists
                | Code::FailedPrecondition
                | Code::PermissionDenied
                | Code::Unauthenticated
                | Code::Unimplemented
        );
        !rejected && !never_sent(status)
    }

    /// Texto para el modelo: código gRPC, mensaje y, si hace falta, qué hacer.
    pub fn describe(&self, effect: Effect) -> String {
        let message = match self {
            Self::Invalid(m) => m.as_str(),
            Self::WritesDisabled => {
                "gnucash-mcp está en modo de solo lectura; el usuario debe iniciarlo con \
                 --allow-writes para permitir escrituras"
            }
            Self::Rpc(s) => s.message(),
        };
        let mut text = format!("{}: {message}", code_name(self.code()));
        if let Self::Rpc(s) = self
            && never_sent(s)
        {
            text.push_str(
                "\nNo se pudo conectar con gnucash-engine-server, así que la petición no se \
                 envió. Comprueba que el daemon esté corriendo.",
            );
        }
        if effect != Effect::Read && self.outcome_unknown() {
            text.push_str(
                "\nRESULTADO DESCONOCIDO: la operación pudo haberse aplicado en el libro. ",
            );
            text.push_str(match effect {
                Effect::KeyedWrite => {
                    "Para reintentar sin duplicar, repite la llamada con los mismos datos y la \
                     misma idempotency_key."
                }
                _ => "Consulta el libro antes de repetirla: repetir puede duplicarla.",
            });
        }
        text
    }
}

/// La conexión no llegó a abrirse: el daemon no recibió nada.
fn never_sent(status: &Status) -> bool {
    let mut source = status.source();
    while let Some(e) = source {
        if e.is::<ConnectError>() {
            return true;
        }
        source = e.source();
    }
    false
}

/// Nombre canónico de gRPC, el que usa la documentación del contrato.
pub fn code_name(code: Code) -> &'static str {
    match code {
        Code::Ok => "OK",
        Code::Cancelled => "CANCELLED",
        Code::Unknown => "UNKNOWN",
        Code::InvalidArgument => "INVALID_ARGUMENT",
        Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
        Code::NotFound => "NOT_FOUND",
        Code::AlreadyExists => "ALREADY_EXISTS",
        Code::PermissionDenied => "PERMISSION_DENIED",
        Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
        Code::FailedPrecondition => "FAILED_PRECONDITION",
        Code::Aborted => "ABORTED",
        Code::OutOfRange => "OUT_OF_RANGE",
        Code::Unimplemented => "UNIMPLEMENTED",
        Code::Internal => "INTERNAL",
        Code::Unavailable => "UNAVAILABLE",
        Code::DataLoss => "DATA_LOSS",
        Code::Unauthenticated => "UNAUTHENTICATED",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_avisa_si_la_escritura_pudo_aplicarse() {
        let lost = || Failure::Rpc(Status::unavailable("connection reset"));
        let text = lost().describe(Effect::Write);
        assert!(text.starts_with("UNAVAILABLE: connection reset"), "{text}");
        assert!(text.contains("RESULTADO DESCONOCIDO"), "{text}");
        assert!(text.contains("Consulta el libro"), "{text}");
        let text = lost().describe(Effect::KeyedWrite);
        assert!(text.contains("misma idempotency_key"), "{text}");
        assert_eq!(
            lost().describe(Effect::Read),
            "UNAVAILABLE: connection reset"
        );

        let rejected = Failure::Rpc(Status::invalid_argument("no cuadra"));
        assert_eq!(
            rejected.describe(Effect::Write),
            "INVALID_ARGUMENT: no cuadra"
        );
    }
}
