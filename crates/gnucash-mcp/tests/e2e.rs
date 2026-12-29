//! Un cliente MCP por stdio contra `gnucash-mcp` y un daemon real con un libro
//! SQLite temporal.
//!
//! El daemon es otro binario del workspace y cargo no lo compila para este
//! test: `cargo build -p gnucash-server` antes, o `GNUCASH_ENGINE_SERVER` con
//! su ruta.
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rmcp::model::{CallToolRequestParams, ErrorCode, ProtocolVersion, RequestParamsMeta, Tool};
use rmcp::service::{RunningService, ServiceError};
use rmcp::transport::TokioChildProcess;
use rmcp::{ClientLifecycleMode, ClientServiceExt, RoleClient};
use serde_json::{Value, json};
use tempfile::TempDir;

const MCP: &str = env!("CARGO_BIN_EXE_gnucash-mcp");

fn daemon_binary() -> PathBuf {
    let path = std::env::var_os("GNUCASH_ENGINE_SERVER").map_or_else(
        || Path::new(MCP).with_file_name("gnucash-engine-server"),
        PathBuf::from,
    );
    assert!(
        path.exists(),
        "falta {}: corre `cargo build -p gnucash-server` o define GNUCASH_ENGINE_SERVER",
        path.display()
    );
    path
}

fn free_address() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap()
}

/// Daemon que muere con el test.
struct Daemon {
    child: Child,
    address: SocketAddr,
}

impl Daemon {
    fn start(dir: &TempDir, address: SocketAddr) -> Self {
        let child = Command::new(daemon_binary())
            .arg("--book")
            .arg(format!("sqlite3://{}/book.gnucash", dir.path().display()))
            .args(["--create-if-missing", "--listen", &address.to_string()])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut daemon = Self { child, address };
        let start = Instant::now();
        while TcpStream::connect(address).is_err() {
            assert!(start.elapsed() < Duration::from_secs(60), "no arrancó");
            assert!(daemon.child.try_wait().unwrap().is_none(), "terminó solo");
            std::thread::sleep(Duration::from_millis(50));
        }
        daemon
    }

    /// Apagado ordenado, que libera el lock del libro.
    fn stop(mut self) {
        let pid = self.child.id().to_string();
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
        self.child.wait().unwrap();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Client {
    service: RunningService<RoleClient, ()>,
    tools: Vec<Tool>,
    called: Mutex<BTreeSet<String>>,
}

fn discover() -> ClientLifecycleMode {
    ClientLifecycleMode::Discover {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
    }
}

impl Client {
    async fn start(address: SocketAddr, args: &[&str], mode: ClientLifecycleMode) -> Self {
        let mut command = tokio::process::Command::new(MCP);
        command
            .args(["--addr", &format!("http://{address}")])
            .args(args);
        let transport = TokioChildProcess::new(command).unwrap();
        let service = ().serve_with_lifecycle(transport, mode).await.unwrap();
        let tools = service.list_all_tools().await.unwrap();
        Self {
            service,
            tools,
            called: Mutex::default(),
        }
    }

    async fn writer(address: SocketAddr) -> Self {
        Self::start(address, &["--allow-writes"], discover()).await
    }

    /// `Ok` con `structuredContent` o `Err` con el texto de `isError`.
    async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        self.called.lock().unwrap().insert(name.to_owned());
        let params = CallToolRequestParams::new(name.to_owned())
            .with_arguments(args.as_object().unwrap().clone());
        let result = self.service.call_tool(params).await.unwrap();
        if result.is_error == Some(true) {
            assert!(result.structured_content.is_none());
            return Err(result.content[0].as_text().unwrap().text.clone());
        }
        let value = result.structured_content.expect("structuredContent");
        let tool = self.tools.iter().find(|t| t.name == name).unwrap();
        let schema = Value::Object((**tool.output_schema.as_ref().unwrap()).clone());
        check(&schema, &schema, &value, name);
        Ok(value)
    }

    async fn ok(&self, name: &str, args: Value) -> Value {
        match self.call(name, args).await {
            Ok(v) => v,
            Err(e) => panic!("{name}: {e}"),
        }
    }

    async fn err(&self, name: &str, args: Value) -> String {
        match self.call(name, args).await {
            Ok(v) => panic!("{name} debía fallar: {v}"),
            Err(e) => e,
        }
    }

    fn names(&self) -> BTreeSet<String> {
        self.tools.iter().map(|t| t.name.to_string()).collect()
    }
}

/// Valida `value` con el subconjunto de JSON Schema que usan las tools.
fn check(root: &Value, schema: &Value, value: &Value, at: &str) {
    if let Some(reference) = schema["$ref"].as_str() {
        let target = root.pointer(reference.trim_start_matches('#')).unwrap();
        return check(root, target, value, at);
    }
    if let Some(options) = schema["anyOf"].as_array() {
        let options: Vec<_> = options.iter().filter(|o| o["type"] != "null").collect();
        assert_eq!(options.len(), 1, "{at}: anyOf inesperado");
        return check(root, options[0], value, at);
    }
    let kind = match value {
        Value::String(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "integer",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Null => panic!("{at}: null"),
    };
    let expected = &schema["type"];
    let matches = expected == kind
        || expected
            .as_array()
            .is_some_and(|t| t.contains(&json!(kind)));
    assert!(matches, "{at}: {kind}, y el esquema dice {expected}");
    if let Some(values) = schema["enum"].as_array() {
        assert!(values.contains(value), "{at}: {value} no está en el enum");
    }
    if let Value::Array(items) = value {
        for (i, item) in items.iter().enumerate() {
            check(root, &schema["items"], item, &format!("{at}[{i}]"));
        }
    }
    if let Value::Object(fields) = value {
        for required in schema["required"].as_array().into_iter().flatten() {
            let required = required.as_str().unwrap();
            assert!(fields.contains_key(required), "{at}: falta {required}");
        }
        for (k, v) in fields {
            let property = &schema["properties"][k];
            assert!(!property.is_null(), "{at}: {k} no está en el esquema");
            check(root, property, v, &format!("{at}.{k}"));
        }
    }
}

fn text(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("no es string: {v}"))
        .to_owned()
}

async fn account(c: &Client, name: &str, kind: &str, parent: Option<&str>) -> Value {
    let mut args = json!({"name": name, "type": kind, "commodity": "USD"});
    if let Some(parent) = parent {
        args["parent"] = json!(parent);
    }
    c.ok("create_account", args).await
}

fn expense(key: &str, value: &str) -> Value {
    json!({
        "post_date": "2026-12-15", "currency": "USD", "description": "Almuerzo",
        "idempotency_key": key,
        "splits": [
            {"account": "Comida", "value": value, "memo": "menú"},
            {"account": "Banco", "value": format!("-{value}")},
        ],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn las_35_tools() {
    let dir = TempDir::new().unwrap();
    let daemon = Daemon::start(&dir, free_address());
    let c = Client::writer(daemon.address).await;
    assert_eq!(c.names().len(), 35);

    // Cuentas
    assert_eq!(c.ok("get_book_info", json!({})).await["read_only"], false);
    let cursor = c.ok("watch_events", json!({})).await["cursor"].clone();
    account(&c, "Activos", "asset", None).await;
    let banco = account(&c, "Banco", "bank", None).await;
    assert_eq!(banco["type"], "bank");
    assert_eq!(banco["commodity"], "USD");
    account(&c, "Comida", "expense", None).await;
    account(&c, "Ventas", "income", None).await;
    let cxc = account(&c, "CxC", "receivable", Some("Activos")).await;
    assert_eq!(cxc["full_name"], "Activos:CxC");
    let accounts = c.ok("list_accounts", json!({})).await;
    assert_eq!(accounts["accounts"].as_array().unwrap().len(), 5);
    // Por GUID, también en mayúsculas.
    let guid = text(&banco["guid"]).to_uppercase();
    let found = c.ok("get_account", json!({"account": guid})).await;
    assert_eq!(found["name"], "Banco");

    // Eventos
    let args = json!({"cursor": cursor, "entity_types": ["Account"], "wait_seconds": 5});
    let events = c.ok("watch_events", args).await;
    assert_eq!(events["lost"], false);
    let list = events["events"].as_array().unwrap();
    assert!(!list.is_empty());
    assert!(
        list.iter().all(|e| e["entity_type"] == "Account"),
        "{list:?}"
    );
    let e = c.err("watch_events", json!({"cursor": "x"})).await;
    assert!(e.starts_with("INVALID_ARGUMENT"), "{e}");

    // Transacciones
    let tx = c.ok("create_transaction", expense("a", "12.34")).await;
    assert_eq!(tx["splits"][0]["value"], "12.34");
    assert_eq!(tx["splits"][1]["value"], "-12.34");
    let got = c.ok("get_transaction", json!({"guid": tx["guid"]})).await;
    assert_eq!(got["splits"][0]["memo"], "menú");
    let batch = json!({"transactions": [expense("b", "1.00"), expense("c", "2.00")]});
    let batch = c.ok("batch_create_transactions", batch).await;
    let doomed = &batch["transactions"][0]["guid"];
    c.ok("delete_transaction", json!({"guid": doomed})).await;
    let e = c.err("get_transaction", json!({"guid": doomed})).await;
    assert!(e.starts_with("NOT_FOUND"), "{e}");
    let balance = json!({"account": "Banco", "as_of": "2026-12-31"});
    let balance = c.ok("get_balance", balance).await;
    assert_eq!(balance["balance"], "-14.34");
    assert_eq!(balance["as_of"], "2026-12-31");
    let register = c
        .ok(
            "get_account_register",
            json!({"account": "Banco", "limit": 1}),
        )
        .await;
    assert_eq!(register["truncated"], true);
    assert_eq!(register["total_entries"], 2);
    assert_eq!(register["entries"].as_array().unwrap().len(), 1);
    assert_eq!(
        register["entries"][0]["balance"],
        register["closing_balance"]
    );

    // Confirmaciones del ADR 0005
    let split = &tx["splits"][1]["guid"];
    let state = |s: &str| json!({"split_guid": split, "reconcile_state": s});
    let done = c.ok("set_reconcile_state", state("y")).await;
    assert_eq!(done["reconcile_state"], "y");
    let e = c.err("set_reconcile_state", state("n")).await;
    assert_eq!(e.lines().count(), 1, "rechazo claro, sin aviso: {e}");
    assert!(e.starts_with("FAILED_PRECONDITION"), "{e}");
    let mut confirmed = state("n");
    confirmed["confirm_unreconcile"] = json!(true);
    c.ok("set_reconcile_state", confirmed).await;
    let mut price =
        json!({"commodity": "EUR", "currency": "USD", "date": "2026-12-19", "value": "1.085"});
    assert_eq!(c.ok("add_price", price.clone()).await["value"], "1.085");
    let e = c.err("add_price", price.clone()).await;
    assert!(e.starts_with("ALREADY_EXISTS"), "{e}");
    price["replace_existing"] = json!(true);
    c.ok("add_price", price).await;

    // Lotes
    let lot = c
        .ok("create_lot", json!({"account": "Banco", "title": "L1"}))
        .await;
    let args = json!({"lot_guid": lot["guid"], "split_guid": split});
    let lot = c.ok("add_split_to_lot", args).await;
    assert_eq!(lot["split_guids"], json!([split]));
    let lots = c.ok("list_lots", json!({"account": "Banco"})).await;
    assert_eq!(lots["lots"][0]["title"], "L1");

    // Programadas
    let sx = json!({
        "name": "Arriendo", "currency": "USD", "occurrences": 12,
        "recurrence": {"period": "month", "start": "2027-01-05"},
        "splits": [{"account": "Comida", "amount": "500"}, {"account": "Banco", "amount": "-500"}],
    });
    let sx = c.ok("create_scheduled_transaction", sx).await;
    assert_eq!(sx["schedule"][0]["period"], "month");
    let all = c.ok("list_scheduled_transactions", json!({})).await;
    assert_eq!(all["scheduled_transactions"][0]["guid"], sx["guid"]);
    let next = json!({"guid": sx["guid"], "count": 2});
    let next = c.ok("get_next_occurrences", next).await;
    assert_eq!(next["dates"], json!(["2027-01-05", "2027-02-05"]));

    // Presupuestos
    let budget = json!({
        "name": "2027", "num_periods": 12,
        "recurrence": {"period": "month", "start": "2027-01-01"},
    });
    let budget = c.ok("create_budget", budget).await;
    let all = c.ok("list_budgets", json!({})).await;
    assert_eq!(all["budgets"][0]["guid"], budget["guid"]);
    let cell = json!({"budget_guid": budget["guid"], "account": "Comida", "period": 0});
    let mut set = cell.clone();
    set["amount"] = json!("300.00");
    c.ok("set_budget_amount", set).await;
    let amount = c.ok("get_budget_amount", cell).await;
    assert_eq!(amount["is_set"], true);
    assert_eq!(amount["period_start"], "2027-01-01");

    // Negocios
    let party = |name: &str| json!({"name": name, "currency": "USD"});
    let customer = c.ok("create_customer", party("ACME")).await;
    c.ok("get_customer", json!({"guid": customer["guid"]}))
        .await;
    let all = c.ok("list_customers", json!({})).await;
    assert_eq!(all["parties"][0]["name"], "ACME");
    let vendor = c.ok("create_vendor", party("Proveedor")).await;
    c.ok("get_vendor", json!({"guid": vendor["guid"]})).await;
    let all = c.ok("list_vendors", json!({})).await;
    assert_eq!(all["parties"][0]["name"], "Proveedor");
    let invoice = json!({"owner_guid": customer["guid"], "date_opened": "2026-12-01"});
    let invoice = c.ok("create_invoice", invoice).await["guid"].clone();
    let entry =
        json!({"invoice_guid": invoice, "account": "Ventas", "quantity": "2", "price": "50"});
    c.ok("add_invoice_entry", entry).await;
    let post = json!({
        "invoice_guid": invoice, "account": "Activos:CxC",
        "post_date": "2026-12-02", "due_date": "2026-12-30",
    });
    assert_eq!(c.ok("post_invoice", post).await["posted"], true);
    let payment = json!({
        "owner_guid": customer["guid"], "posted_account": "Activos:CxC",
        "transfer_account": "Banco", "amount": "100", "date": "2026-12-10",
    });
    let payment = c.ok("apply_payment", payment).await;
    assert!(payment["transaction"].is_object());
    let paid = c.ok("get_invoice", json!({"guid": invoice})).await;
    assert_eq!(paid["paid"], true);
    assert_eq!(paid["date_due"], "2026-12-30");
    let all = c
        .ok("list_invoices", json!({"owner_guid": customer["guid"]}))
        .await;
    assert_eq!(all["invoices"].as_array().unwrap().len(), 1);

    assert_eq!(*c.called.lock().unwrap(), c.names(), "tools sin llamar");
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_allow_writes_no_escribe() {
    let dir = TempDir::new().unwrap();
    let daemon = Daemon::start(&dir, free_address());
    // Con el handshake `initialize` de las revisiones anteriores.
    let c = Client::start(daemon.address, &[], ClientLifecycleMode::Initialize).await;
    assert_eq!(c.names().len(), 18);

    let all = Client::writer(daemon.address).await;
    let writes: BTreeSet<_> = all.names().difference(&c.names()).cloned().collect();
    assert_eq!(writes.len(), 17);
    for name in &writes {
        let e = c.err(name, json!({})).await;
        assert!(e.starts_with("PERMISSION_DENIED"), "{name}: {e}");
    }
    let args = json!({"name": "X", "type": "bank", "commodity": "USD"});
    c.err("create_account", args).await;
    let accounts = c.ok("list_accounts", json!({})).await;
    assert_eq!(accounts["accounts"], json!([]));

    let unknown = c
        .service
        .call_tool(CallToolRequestParams::new("borrar_todo"));
    match unknown.await {
        Err(ServiceError::McpError(e)) => assert_eq!(e.code, ErrorCode::INVALID_PARAMS),
        other => panic!("debía ser un error de protocolo: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reintentar_con_la_misma_clave_no_duplica() {
    let dir = TempDir::new().unwrap();
    let daemon = Daemon::start(&dir, free_address());
    let c = Client::writer(daemon.address).await;
    account(&c, "Banco", "bank", None).await;
    account(&c, "Comida", "expense", None).await;

    let first = c.ok("create_transaction", expense("k", "12.34")).await;
    let again = c.ok("create_transaction", expense("k", "12.34")).await;
    assert_eq!(first["replayed"], false);
    assert_eq!(again["replayed"], true);
    assert_eq!(first["guid"], again["guid"]);

    // Entradas que no llegan al daemon.
    let mut bad = expense("n", "1.00");
    bad["splits"][1]["value"] = json!(-1.0);
    let e = c.err("create_transaction", bad).await;
    assert!(
        e.contains("splits[1].value") && e.contains("no un número JSON"),
        "{e}"
    );
    let mut bad = expense("n", "1.00");
    bad.as_object_mut().unwrap().remove("idempotency_key");
    let e = c.err("create_transaction", bad).await;
    assert!(e.contains("idempotency_key"), "{e}");
    let mut bad = expense("n", "1.00");
    bad["fecha"] = json!("2026-12-15");
    let e = c.err("create_transaction", bad).await;
    assert!(e.contains("fecha"), "{e}");

    let register = c
        .ok("get_account_register", json!({"account": "Banco"}))
        .await;
    assert_eq!(register["total_entries"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn el_daemon_se_cae_y_vuelve() {
    let dir = TempDir::new().unwrap();
    let address = free_address();
    let c = Client::writer(address).await;
    let create = json!({"name": "Banco", "type": "bank", "commodity": "USD"});
    let e = c.err("create_account", create.clone()).await;
    assert!(e.starts_with("UNAVAILABLE"), "{e}");
    assert!(e.contains("no se envió"), "{e}");
    assert!(!e.contains("RESULTADO DESCONOCIDO"), "{e}");

    let daemon = Daemon::start(&dir, address);
    let cursor = c.ok("watch_events", json!({})).await["cursor"].clone();
    c.ok("create_account", create).await;
    daemon.stop();

    // El stream se cortó: hay que releer, y seguir con el cursor nuevo.
    let _daemon = Daemon::start(&dir, address);
    let args = json!({"cursor": cursor, "wait_seconds": 10});
    let events = c.ok("watch_events", args).await;
    assert_eq!(events["lost"], true);
    account(&c, "Comida", "expense", None).await;
    let args = json!({"cursor": events["cursor"], "wait_seconds": 10});
    let events = c.ok("watch_events", args).await;
    assert_eq!(events["lost"], false);
    assert_ne!(events["events"], json!([]));
}

/// Un "daemon" que recibe la petición y corta la conexión sin responder.
#[tokio::test(flavor = "multi_thread")]
async fn respuesta_perdida() {
    const TRACEPARENT: &str = "00-0af7651916cd43dd8448eb211c80319c-00f067aa0ba902b7-01";

    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let mut connection = h2::server::handshake(socket).await.unwrap();
            if let Some(Ok((request, _))) = connection.accept().await {
                tx.send(request.into_parts().0).unwrap();
            }
        }
    });

    let c = Client::writer(address).await;
    let payment = json!({
        "owner_guid": "x", "posted_account": "CxC", "transfer_account": "Banco",
        "amount": "100", "date": "2026-12-10",
    });
    let mut params = CallToolRequestParams::new("apply_payment")
        .with_arguments(payment.as_object().unwrap().clone());
    params.set_traceparent(TRACEPARENT);
    let result = c.service.call_tool(params).await.unwrap();
    assert_eq!(result.is_error, Some(true));
    let e = &result.content[0].as_text().unwrap().text;
    assert!(e.contains("RESULTADO DESCONOCIDO"), "{e}");
    assert!(e.contains("Consulta el libro"), "{e}");

    let request = requests.recv().await.unwrap();
    assert!(request.uri.path().ends_with("/ApplyPayment"));
    assert_eq!(request.headers["traceparent"], TRACEPARENT);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(requests.try_recv().is_err(), "reintentó una escritura");

    let e = c.err("create_transaction", expense("k", "1.00")).await;
    assert!(e.contains("misma idempotency_key"), "{e}");
}
