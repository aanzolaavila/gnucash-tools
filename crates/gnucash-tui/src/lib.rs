//! TUI estilo GnuCash sobre el gnucash-engine-server.
//!
//! El estado ([`app::App`]) y el dibujo ([`ui`]) no hacen E/S: cada tecla
//! produce una [`app::Action`] que `main` ejecuta contra el servidor con
//! [`client::Client`]. Así el comportamiento se prueba sin red, con
//! `ratatui::backend::TestBackend`.
#![forbid(unsafe_code)]

pub mod app;
pub mod client;
pub mod form;
pub mod money;
pub mod tree;
pub mod ui;

/// Stubs generados desde `proto/gnucash/v1/gnucash.proto`.
#[allow(missing_debug_implementations, clippy::all)]
pub mod pb {
    tonic::include_proto!("gnucash.v1");
}
