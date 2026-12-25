//! gnucash-tui: interfaz de terminal estilo GnuCash sobre el gnucash-engine-server.
#![forbid(unsafe_code)]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Parser;
use gnucash_tui::app::{Action, App};
use gnucash_tui::client::{Client, describe};
use gnucash_tui::pb::Date;
use gnucash_tui::ui;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Dirección del servidor gRPC.
    #[arg(long, default_value = "http://127.0.0.1:50051", env = "GNUCASH_ADDR")]
    addr: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let mut client = Client::connect(&args.addr)
        .await
        .map_err(|e| format!("no se pudo conectar a {}: {e}", args.addr))?;

    let mut app = App::new(today());
    app.book = client.book_info().await.ok();
    refresh(&mut client, &mut app).await;

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut client, &mut app).await;
    ratatui::restore();
    result
}

async fn run(
    terminal: &mut ratatui::DefaultTerminal,
    client: &mut Client,
    app: &mut App,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        terminal.draw(|f| ui::draw(f, app))?;
        if !event::poll(Duration::from_millis(250))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match app.handle_key(key) {
            Action::None => {}
            Action::Quit => return Ok(()),
            Action::Refresh => refresh(client, app).await,
            Action::OpenRegister(guid) => match client.register(&guid).await {
                Ok(r) => {
                    app.status = format!("{} movimientos", r.entries.len());
                    app.set_register(r);
                }
                Err(e) => app.status = format!("Error: {}", describe(&e)),
            },
            Action::CreateTransaction(req) => match client.create_transaction(*req).await {
                Ok(tx) => {
                    refresh(client, app).await;
                    app.transaction_created(&tx.description);
                }
                Err(e) => app.status = format!("Error: {}", describe(&e)),
            },
            Action::DeleteTransaction(guid) => match client.delete_transaction(&guid).await {
                Ok(()) => {
                    refresh(client, app).await;
                    app.status = "Transacción borrada".into();
                }
                Err(e) => app.status = format!("Error: {}", describe(&e)),
            },
        }
    }
}

/// Recarga cuentas y, si hay un registro abierto, también ese registro.
async fn refresh(client: &mut Client, app: &mut App) {
    match client.list_accounts().await {
        Ok(accounts) => {
            app.status = format!("{} cuentas", accounts.len());
            app.set_accounts(accounts);
        }
        Err(e) => {
            app.status = format!("Error: {}", describe(&e));
            return;
        }
    }
    let open = app.register.as_ref().map(|r| (r.account().guid, app.tab));
    if let Some((guid, tab)) = open {
        match client.register(&guid).await {
            Ok(r) => {
                app.set_register(r);
                app.tab = tab;
            }
            Err(e) => app.status = format!("Error: {}", describe(&e)),
        }
    }
}

/// Fecha local de hoy (UTC; suficiente para el valor por defecto del formulario).
fn today() -> Date {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    // Algoritmo de días civiles (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as i32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as i32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    Date { year, month, day }
}
