//! Tests de estado y render con `TestBackend` (sin servidor).
use gnucash_tui::app::{Action, App, Tab};
use gnucash_tui::pb::{
    Account, AccountRegister, AccountType, CommodityRef, Date, Numeric, RegisterEntry, account_ref,
};
use gnucash_tui::ui;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn n(num: i64) -> Option<Numeric> {
    Some(Numeric { num, denom: 100 })
}

fn acc(guid: &str, name: &str, full: &str, parent: &str, t: AccountType, bal: i64) -> Account {
    Account {
        guid: guid.into(),
        name: name.into(),
        full_name: full.into(),
        parent_guid: parent.into(),
        r#type: t as i32,
        commodity: Some(CommodityRef {
            namespace: "CURRENCY".into(),
            mnemonic: "USD".into(),
        }),
        balance: n(bal),
        total_balance: n(bal),
        ..Default::default()
    }
}

fn accounts() -> Vec<Account> {
    vec![
        acc("root", "Root", "", "", AccountType::Root, 0),
        acc("a", "Activos", "Activos", "root", AccountType::Asset, 0),
        acc(
            "b",
            "Banco",
            "Activos:Banco",
            "a",
            AccountType::Bank,
            123456,
        ),
        acc("g", "Gastos", "Gastos", "root", AccountType::Expense, 0),
        acc(
            "c",
            "Comida",
            "Gastos:Comida",
            "g",
            AccountType::Expense,
            5000,
        ),
    ]
}

fn key(c: KeyCode) -> KeyEvent {
    KeyEvent::new(c, KeyModifiers::NONE)
}

fn date() -> Date {
    Date {
        year: 2026,
        month: 12,
        day: 21,
    }
}

fn screen(app: &mut App) -> String {
    let mut t = Terminal::new(TestBackend::new(120, 20)).unwrap();
    t.draw(|f| ui::draw(f, app)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn register() -> AccountRegister {
    let e = |num: &str, desc: &str, tr: &str, splits, amt, bal| RegisterEntry {
        transaction_guid: format!("tx-{num}"),
        post_date: Some(date()),
        num: num.into(),
        description: desc.into(),
        transfer_account: tr.into(),
        split_count: splits,
        reconcile_state: "n".into(),
        amount: n(amt),
        balance: n(bal),
        ..Default::default()
    };
    AccountRegister {
        account: Some(accounts()[2].clone()),
        entries: vec![
            e("1", "Sueldo", "Ingresos:Sueldo", 2, 200000, 200000),
            e("2", "Mercado", "", 3, -76544, 123456),
        ],
        closing_balance: n(123456),
        ..Default::default()
    }
}

#[test]
fn arbol_de_cuentas() {
    let mut app = App::new(date());
    app.set_accounts(accounts());
    let s = screen(&mut app);
    assert!(s.contains("Nombre de la cuenta"), "{s}");
    assert!(s.contains("▾ Activos"));
    assert!(s.contains("Banco") && s.contains("1,234.56"));
    assert!(!s.contains("Root"));
    // Plegar "Activos" oculta "Banco".
    app.handle_key(key(KeyCode::Left));
    assert!(!screen(&mut app).contains("Banco"));
    // Bajar a Gastos y abrir su registro.
    app.handle_key(key(KeyCode::Down));
    assert_eq!(
        app.handle_key(key(KeyCode::Enter)),
        Action::OpenRegister("g".into())
    );
}

#[test]
fn registro_y_split_transaction() {
    let mut app = App::new(date());
    app.set_accounts(accounts());
    app.set_register(register());
    assert_eq!(app.tab, Tab::Register);
    let s = screen(&mut app);
    assert!(
        s.contains("Transferencia") && s.contains("Débito") && s.contains("Crédito"),
        "{s}"
    );
    assert!(s.contains("Ingresos:Sueldo"));
    assert!(s.contains("-- Split Transaction --"));
    assert!(s.contains("2,000.00") && s.contains("765.44"));
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.tab, Tab::Accounts);
}

#[test]
fn captura_de_transaccion() {
    let mut app = App::new(date());
    app.set_accounts(accounts());
    app.set_register(register());
    app.handle_key(key(KeyCode::Char('n')));
    assert!(screen(&mut app).contains("Nueva transacción"));
    let typ = |app: &mut App, s: &str| {
        s.chars().for_each(|c| {
            app.handle_key(key(KeyCode::Char(c)));
        })
    };
    app.handle_key(key(KeyCode::Tab)); // fecha por defecto
    typ(&mut app, "7");
    app.handle_key(key(KeyCode::Tab));
    typ(&mut app, "Almuerzo");
    app.handle_key(key(KeyCode::Tab));
    typ(&mut app, "gastos:c"); // se autocompleta
    app.handle_key(key(KeyCode::Tab));
    app.handle_key(key(KeyCode::Tab)); // débito vacío
    typ(&mut app, "12.5");
    let Action::CreateTransaction(req) = app.handle_key(key(KeyCode::Enter)) else {
        panic!("{}", app.status)
    };
    assert_eq!(req.currency, "USD");
    assert_eq!(req.description, "Almuerzo");
    assert_eq!(req.post_date, Some(date()));
    let s = &req.splits;
    assert_eq!(
        s[0].value,
        Some(Numeric {
            num: -1250,
            denom: 100
        })
    );
    assert_eq!(
        s[1].value,
        Some(Numeric {
            num: 1250,
            denom: 100
        })
    );
    assert_eq!(
        s[1].account.as_ref().unwrap().r#ref,
        Some(account_ref::Ref::Guid("c".into()))
    );
    app.transaction_created("Almuerzo");
    assert!(screen(&mut app).contains("Transacción registrada"));
}

#[test]
fn borrar_pide_confirmacion() {
    let mut app = App::new(date());
    app.set_register(register());
    assert_eq!(app.handle_key(key(KeyCode::Delete)), Action::None);
    assert!(screen(&mut app).contains("¿Borrar"));
    assert_eq!(
        app.handle_key(key(KeyCode::Char('s'))),
        Action::DeleteTransaction("tx-2".into())
    );
}
