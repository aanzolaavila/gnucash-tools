//! Servidor MCP que ofrece el API del gnucash-engine-server a un asistente
//! (ver docs/adr/0004-servidor-mcp-sobre-grpc.md).
//!
//! Es un cliente gRPC más: traduce formatos ([`format`], [`types`]), limita
//! respuestas y decide qué tools ofrece ([`tools`], [`server`]). Las reglas
//! contables están en el daemon.
#![forbid(unsafe_code)]

pub mod client;
pub mod events;
pub mod format;
pub mod server;
pub mod tools;
pub mod types;

/// Stubs generados desde `proto/gnucash/v1/gnucash.proto`.
#[allow(missing_debug_implementations, clippy::all)]
pub mod pb {
    tonic::include_proto!("gnucash.v1");
    pub const FILE_DESCRIPTOR_SET: &[u8] =
        tonic::include_file_descriptor_set!("gnucash_descriptor");
}
