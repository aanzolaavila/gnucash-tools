//! gnucash-mcp: servidor MCP por stdio, cliente del gnucash-engine-server.
#![forbid(unsafe_code)]
use clap::Parser;
use gnucash_mcp::{client, server::Server};
use rmcp::ServiceExt;
use tracing_subscriber::filter::EnvFilter;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Dirección del servidor gRPC.
    #[arg(long, default_value = "http://127.0.0.1:50051", env = "GNUCASH_ADDR")]
    addr: String,
    /// Ofrece también las tools que modifican el libro.
    #[arg(long)]
    allow_writes: bool,
    /// Registra peticiones y respuestas completas, con importes y memos.
    /// `RUST_LOG` tiene prioridad.
    #[arg(long)]
    debug: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let default = if args.debug {
        "info,gnucash_mcp=debug"
    } else {
        "warn,gnucash_mcp=info"
    };
    // stdout es exclusivo del protocolo.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default)),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    // No espera al daemon: mientras no responda, las tools dan UNAVAILABLE.
    let channel = client::channel(&args.addr)
        .map_err(|e| format!("dirección inválida {:?}: {e}", args.addr))?;
    tracing::info!(addr = %args.addr, allow_writes = args.allow_writes, "gnucash-mcp started");
    Server::new(channel, args.allow_writes)
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
