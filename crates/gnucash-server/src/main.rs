//! gnucash-engine-server: expone el motor de GnuCash por gRPC.
#![forbid(unsafe_code)]

mod business;
mod convert;
mod error;
mod services;
mod telemetry;

use std::net::SocketAddr;
use std::sync::Arc;

use clap::{Parser, ValueEnum};
use gnucash::{Engine, EngineConfig, SessionMode};

pub mod pb {
    tonic::include_proto!("gnucash.v1");
    pub const FILE_DESCRIPTOR_SET: &[u8] =
        tonic::include_file_descriptor_set!("gnucash_descriptor");
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Mode {
    /// Mantiene el libro abierto y bloqueado.
    Persistent,
    /// Abre y cierra en cada RPC; las lecturas no toman el lock.
    PerRequest,
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// URI del libro: sqlite3:///ruta, xml:///ruta, postgres://…, mysql://…
    #[arg(long)]
    book: String,
    #[arg(long, default_value = "0.0.0.0:50051")]
    listen: SocketAddr,
    #[arg(long, value_enum, default_value_t = Mode::Persistent)]
    session_mode: Mode,
    /// Rechaza toda escritura.
    #[arg(long)]
    read_only: bool,
    /// Crea el libro si no existe.
    #[arg(long)]
    create_if_missing: bool,
    /// Separador de nombres de cuenta (preferencia de la GUI).
    #[arg(long, default_value = ":")]
    account_separator: String,
    /// Logs detallados: peticiones y respuestas completas y ciclo de vida de
    /// la sesión del motor. `RUST_LOG` tiene prioridad.
    #[arg(long)]
    debug: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let telemetry = telemetry::init(args.debug)?;
    let mut cfg = EngineConfig::new(args.book);
    cfg.mode = match args.session_mode {
        Mode::Persistent => SessionMode::Persistent,
        Mode::PerRequest => SessionMode::PerRequest,
    };
    cfg.read_only = args.read_only;
    cfg.create_if_missing = args.create_if_missing;
    cfg.account_separator = args.account_separator;

    let engine = match Engine::start(cfg) {
        Ok(e) => Arc::new(e),
        Err(e) => {
            tracing::error!(error = %e, "cannot start the engine");
            drop(telemetry); // exit() no ejecuta destructores: vaciar antes
            std::process::exit(1);
        }
    };
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let svc = services::Services::new(engine.clone(), stop_rx);
    let reflection = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(pb::FILE_DESCRIPTOR_SET)
        .build_v1()?;

    tracing::info!(
        listen = %args.listen,
        book = %engine.config().public_uri(),
        gnucash = engine.gnucash_version(),
        session_mode = ?engine.config().mode,
        read_only = engine.config().read_only,
        debug = args.debug,
        otlp = telemetry.otlp_enabled(),
        "gnucash-engine-server listening"
    );
    tonic::transport::Server::builder()
        .trace_fn(telemetry::request_span)
        .add_service(reflection)
        .add_service(pb::book_service_server::BookServiceServer::new(svc.clone()))
        .add_service(pb::account_service_server::AccountServiceServer::new(
            svc.clone(),
        ))
        .add_service(pb::transaction_service_server::TransactionServiceServer::new(svc.clone()))
        .add_service(pb::price_service_server::PriceServiceServer::new(
            svc.clone(),
        ))
        .add_service(pb::lot_service_server::LotServiceServer::new(svc.clone()))
        .add_service(pb::event_service_server::EventServiceServer::new(
            svc.clone(),
        ))
        .add_service(pb::scheduled_service_server::ScheduledServiceServer::new(
            svc.clone(),
        ))
        .add_service(pb::budget_service_server::BudgetServiceServer::new(
            svc.clone(),
        ))
        .add_service(pb::business_service_server::BusinessServiceServer::new(svc))
        .serve_with_shutdown(args.listen, async move {
            shutdown_signal().await;
            let _ = stop_tx.send(true); // cierra los streams de WatchEvents
        })
        .await?;

    // Al soltar la última referencia, el motor cierra la sesión y libera el lock.
    drop(engine);
    tracing::info!("stopped: book closed and lock released");
    Ok(())
}

async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    tracing::info!("shutting down");
}
