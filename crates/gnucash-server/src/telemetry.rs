//! Logs y trazas con `tracing`, exportados con OpenTelemetry.
//!
//! - Siempre: logs legibles en stderr.
//! - `--debug`: nivel `debug` para el servidor y el wrapper del motor
//!   (peticiones y respuestas completas, ciclo de vida de la sesión).
//! - `RUST_LOG` tiene prioridad sobre ambos (sintaxis de `EnvFilter`).
//! - Si hay `OTEL_EXPORTER_OTLP_ENDPOINT` (u `OTEL_EXPORTER_OTLP_{TRACES,LOGS}_ENDPOINT`),
//!   las trazas y los logs se exportan por OTLP/gRPC. El resto de la
//!   configuración usa las variables estándar `OTEL_*` (`OTEL_SERVICE_NAME`,
//!   `OTEL_RESOURCE_ATTRIBUTES`, …).
use std::io::IsTerminal;

use opentelemetry::propagation::Extractor;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tonic::codegen::http;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::prelude::*;

const SERVICE: &str = env!("CARGO_BIN_NAME");
const REQUEST_SPAN: &str = "grpc";

/// Mantiene vivos los exportadores; al soltarse vacía lo pendiente.
#[derive(Debug)]
pub struct Telemetry {
    providers: Option<(SdkTracerProvider, SdkLoggerProvider)>,
}

impl Telemetry {
    pub fn otlp_enabled(&self) -> bool {
        self.providers.is_some()
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        if let Some((traces, logs)) = self.providers.take() {
            let _ = traces.shutdown();
            let _ = logs.shutdown();
        }
    }
}

fn otlp_configured() -> bool {
    [
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
    ]
    .iter()
    .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
}

pub fn init(debug: bool) -> Result<Telemetry, Box<dyn std::error::Error>> {
    let default = if debug {
        "info,gnucash=debug,gnucash_engine_server=debug"
    } else {
        "info"
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));
    // El span raíz `grpc` solo lleva atributos para OpenTelemetry: en consola
    // basta el span de la RPC (`CreateAccount{…}`), que es su hijo.
    let fmt = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(debug)
        .with_thread_names(debug)
        .with_filter(filter_fn(|m| !(m.is_span() && m.name() == REQUEST_SPAN)));

    let mut providers = None;
    let (traces_layer, logs_layer) = if otlp_configured() {
        let resource = Resource::builder().with_service_name(SERVICE).build();
        let traces = SdkTracerProvider::builder()
            .with_resource(resource.clone())
            .with_batch_exporter(
                opentelemetry_otlp::SpanExporter::builder()
                    .with_tonic()
                    .build()?,
            )
            .build();
        let logs = SdkLoggerProvider::builder()
            .with_resource(resource)
            .with_batch_exporter(
                opentelemetry_otlp::LogExporter::builder()
                    .with_tonic()
                    .build()?,
            )
            .build();
        opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
        let traces_layer = tracing_opentelemetry::layer().with_tracer(traces.tracer(SERVICE));
        // Los logs internos del propio exportador no se reexportan (evita bucles).
        let logs_layer = OpenTelemetryTracingBridge::new(&logs).with_filter(filter_fn(|m| {
            !["opentelemetry", "tonic", "h2", "hyper", "tower"]
                .iter()
                .any(|p| m.target().starts_with(p))
        }));
        providers = Some((traces, logs));
        (Some(traces_layer), Some(logs_layer))
    } else {
        (None, None)
    };

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt)
        .with(traces_layer)
        .with(logs_layer)
        .init();
    Ok(Telemetry { providers })
}

/// Span raíz de cada petición gRPC. Continúa la traza del cliente si este
/// envía `traceparent` (W3C Trace Context).
pub fn request_span(req: &http::Request<()>) -> tracing::Span {
    let span = tracing::info_span!(
        REQUEST_SPAN,
        otel.name = %req.uri().path().trim_start_matches('/'),
        otel.kind = "server",
        rpc.system = "grpc",
        rpc.method = %req.uri().path(),
    );
    let parent =
        opentelemetry::global::get_text_map_propagator(|p| p.extract(&Headers(req.headers())));
    let _ = span.set_parent(parent);
    span
}

struct Headers<'a>(&'a http::HeaderMap);

impl Extractor for Headers<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }
    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(|k| k.as_str()).collect()
    }
}
