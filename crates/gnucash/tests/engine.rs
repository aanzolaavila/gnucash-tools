//! Tests de integración contra libros SQLite reales.
//!
//! El motor de GnuCash es global por proceso: córranse con `cargo nextest`,
//! que ejecuta cada test en su propio proceso.
use std::path::{Path, PathBuf};

use gnucash::*;

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    engine: Engine,
}

fn start(mode: SessionMode, create: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.gnucash");
    let mut cfg = EngineConfig::new(format!("sqlite3://{}", path.display()));
    cfg.mode = mode;
    cfg.create_if_missing = create;
    let engine = Engine::start(cfg).expect("engine start");
    Fixture {
        _dir: dir,
        path,
        engine,
    }
}

fn count(path: &Path, table: &str) -> i64 {
    let db = rusqlite::Connection::open(path).unwrap();
    db.query_row(&format!("select count(*) from {table}"), [], |r| r.get(0))
        .unwrap()
}

fn n(num: i64, denom: i64) -> Numeric {
    Numeric::new(num, denom).unwrap()
}

/// Crea Activos(placeholder):Banco y Gastos(placeholder):Comida en USD.
fn seed(engine: &Engine) {
    engine
        .run(|ctx| {
            ctx.write(|book| {
                let usd = book.currency("USD")?.commodity();
                let mk = |name: &str, t, parent, placeholder| NewAccount {
                    name: name.into(),
                    account_type: t,
                    commodity: usd,
                    parent,
                    code: String::new(),
                    description: String::new(),
                    placeholder,
                };
                let activos = book.create_account(mk("Activos", AccountType::Asset, None, true))?;
                book.create_account(mk("Banco", AccountType::Bank, Some(activos), false))?;
                let gastos = book.create_account(mk("Gastos", AccountType::Expense, None, true))?;
                book.create_account(mk("Comida", AccountType::Expense, Some(gastos), false))?;
                Ok(())
            })
        })
        .unwrap();
}

fn post(book: &Book<'_, Writable>, from: &str, to: &str, cents: i64) -> Result<Guid> {
    let acc = |n: &str| {
        book.account(&AccountRef::FullName(n.into()))
            .and_then(PostableAccount::try_from)
    };
    let split = |a, v| SplitInput {
        account: a,
        value: n(v, 100),
        amount: None,
        memo: String::new(),
        action: String::new(),
    };
    let tx = TxBuilder::new(book.currency("USD")?, Date::new(2026, 12, 15)?)
        .description("Supermercado")
        .split(split(acc(to)?, cents))?
        .split(split(acc(from)?, -cents))?
        .balance()?;
    Ok(book.commit_transaction(tx)?.guid())
}

#[test]
fn creates_book_and_persists_through_the_engine() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let guid = f
        .engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 4550)))
        .unwrap();

    let (names, tx) = f
        .engine
        .run(move |ctx| {
            ctx.read(|book| {
                let names: Vec<_> = book
                    .accounts()
                    .iter()
                    .map(|a| (a.full_name(), a.balance().num(), a.is_placeholder()))
                    .collect();
                let t = book.transaction(guid)?;
                let splits: Vec<_> = t
                    .splits()
                    .iter()
                    .map(|s| {
                        (
                            s.account().unwrap().full_name(),
                            s.value().num(),
                            s.reconcile_state(),
                        )
                    })
                    .collect();
                Ok((
                    names,
                    (
                        t.description(),
                        t.post_date(),
                        t.currency().unwrap().iso_code(),
                        splits,
                    ),
                ))
            })
        })
        .unwrap();
    assert_eq!(
        names,
        vec![
            ("Activos".into(), 0, true),
            ("Activos:Banco".into(), -4550, false),
            ("Gastos".into(), 0, true),
            ("Gastos:Comida".into(), 4550, false),
        ]
    );
    assert_eq!(tx.0, "Supermercado");
    assert_eq!(tx.1, Some(Date::new(2026, 12, 15).unwrap()));
    assert_eq!(tx.2, "USD");
    assert_eq!(tx.3.len(), 2);
    assert!(tx.3.iter().all(|s| s.2 == ReconcileState::New));

    // Verificación independiente del motor: está escrito en el archivo y bloqueado.
    assert_eq!(count(&f.path, "transactions"), 1);
    assert_eq!(count(&f.path, "splits"), 2);
    assert_eq!(
        count(&f.path, "accounts"),
        6,
        "4 propias + raíz + raíz de plantillas"
    );
    assert_eq!(
        count(&f.path, "gnclock"),
        1,
        "modo persistente mantiene el lock"
    );

    let path = f.path.clone();
    drop(f.engine);
    assert_eq!(count(&path, "gnclock"), 0, "al detenerse se libera el lock");
}

#[test]
fn rejects_invalid_operations_before_touching_the_book() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let errors = f
        .engine
        .run(|ctx| {
            ctx.write(|book| {
                let usd = book.currency("USD")?;
                let acc = |n: &str| book.account(&AccountRef::FullName(n.into()));
                let banco = PostableAccount::try_from(acc("Activos:Banco")?)?;
                let comida = PostableAccount::try_from(acc("Gastos:Comida")?)?;
                let date = Date::new(2026, 12, 15)?;
                let split = |a, v: Numeric| SplitInput {
                    account: a,
                    value: v,
                    amount: None,
                    memo: String::new(),
                    action: String::new(),
                };
                let base = NewAccount {
                    name: "Banco".into(),
                    account_type: AccountType::Bank,
                    commodity: usd.commodity(),
                    parent: Some(acc("Activos")?),
                    code: String::new(),
                    description: String::new(),
                    placeholder: false,
                };
                Ok(vec![
                    (
                        "unbalanced",
                        TxBuilder::new(usd, date)
                            .split(split(comida, n(100, 100)))?
                            .split(split(banco, n(-99, 100)))?
                            .balance()
                            .err(),
                    ),
                    (
                        "single split",
                        TxBuilder::new(usd, date)
                            .split(split(comida, n(0, 100)))?
                            .balance()
                            .err(),
                    ),
                    (
                        "placeholder",
                        PostableAccount::try_from(acc("Gastos")?).err(),
                    ),
                    (
                        "sub-cent",
                        TxBuilder::new(usd, date)
                            .split(split(comida, n(1001, 1000)))
                            .err(),
                    ),
                    ("unknown account", acc("No:Existe").err()),
                    ("not a currency", book.currency("XYZ").err()),
                    ("duplicate", book.create_account(base.clone()).err()),
                    (
                        "incompatible type",
                        book.create_account(NewAccount {
                            name: "Sueldo".into(),
                            account_type: AccountType::Income,
                            ..base.clone()
                        })
                        .err(),
                    ),
                    (
                        "separator in name",
                        book.create_account(NewAccount {
                            name: "a:b".into(),
                            ..base.clone()
                        })
                        .err(),
                    ),
                    (
                        "NUL byte",
                        book.create_account(NewAccount {
                            name: "a\0b".into(),
                            ..base
                        })
                        .err(),
                    ),
                ])
            })
        })
        .unwrap();

    for (label, err) in &errors {
        let err = err
            .as_ref()
            .unwrap_or_else(|| panic!("{label}: expected an error"));
        let expected = match *label {
            "placeholder" => matches!(err, Error::FailedPrecondition(_)),
            "unknown account" | "not a currency" => matches!(err, Error::NotFound(_)),
            "duplicate" => matches!(err, Error::AlreadyExists(_)),
            _ => matches!(err, Error::InvalidArgument(_)),
        };
        assert!(expected, "{label}: unexpected error {err:?}");
    }
    // Nada de lo rechazado llegó al archivo.
    assert_eq!(count(&f.path, "transactions"), 0);
    assert_eq!(count(&f.path, "accounts"), 6);
}

#[test]
fn deletes_transactions() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let guid = f
        .engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 100)))
        .unwrap();
    assert_eq!(count(&f.path, "transactions"), 1);
    f.engine
        .run(move |ctx| ctx.write(|b| b.delete_transaction(guid)))
        .unwrap();
    assert_eq!(count(&f.path, "transactions"), 0);
    let again = f
        .engine
        .run(move |ctx| ctx.read(|b| b.transaction(guid).map(|_| ())));
    assert!(matches!(again, Err(Error::NotFound(_))));
}

#[test]
fn adds_prices() {
    let f = start(SessionMode::Persistent, true);
    let p = f
        .engine
        .run(|ctx| {
            ctx.write(|book| {
                book.add_price(NewPrice {
                    commodity: book.currency("EUR")?.commodity(),
                    currency: book.currency("USD")?,
                    date: Date::new(2026, 12, 19)?,
                    value: n(10850, 10000),
                    price_type: PriceType::Last,
                })
            })
        })
        .unwrap();
    assert_eq!(
        (p.commodity_mnemonic.as_str(), p.currency.as_str()),
        ("EUR", "USD")
    );
    assert_eq!(p.date, Some(Date::new(2026, 12, 19).unwrap()));
    assert_eq!(p.value, n(10850, 10000));
    assert_eq!(p.source, "user:price");
    assert_eq!(count(&f.path, "prices"), 1);
}

#[test]
fn per_request_mode_releases_lock_and_respects_foreign_locks() {
    // Crear el libro con un primer arranque no es posible en el mismo proceso,
    // así que se crea en modo per-request con create_if_missing.
    let f = start(SessionMode::PerRequest, true);
    seed(&f.engine);
    assert_eq!(
        count(&f.path, "gnclock"),
        0,
        "sin operaciones en curso no hay lock"
    );

    // Simula la GUI de GnuCash abierta en otra máquina.
    rusqlite::Connection::open(&f.path)
        .unwrap()
        .execute(
            "insert into gnclock(hostname, pid) values ('otra-maquina', 4242)",
            [],
        )
        .unwrap();

    let read = f.engine.run(|ctx| ctx.read(|b| Ok(b.accounts().len())));
    assert_eq!(read, Ok(4), "las lecturas no toman el lock");

    let write = f
        .engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 1)));
    assert!(
        matches!(
            write,
            Err(Error::Backend {
                kind: BackendErrorKind::Locked,
                ..
            })
        ),
        "{write:?}"
    );
    assert_eq!(count(&f.path, "transactions"), 0);
}

#[test]
fn read_only_engine_refuses_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.gnucash");
    // No hay libro: con read-only tampoco se puede crear.
    let mut cfg = EngineConfig::new(format!("sqlite3://{}", path.display()));
    cfg.read_only = true;
    cfg.create_if_missing = true;
    let err = Engine::start(cfg).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Backend {
                kind: BackendErrorKind::NotFound,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn engine_starts_only_once_per_process() {
    let f = start(SessionMode::PerRequest, true);
    let second = Engine::start(EngineConfig::new("sqlite3:///tmp/otro.gnucash"));
    assert!(matches!(second, Err(Error::Unavailable(_))));
    assert!(f.engine.gnucash_version().starts_with("5.14"));
}
