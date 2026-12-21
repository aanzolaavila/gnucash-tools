//! Helpers compartidos por los tests de integración.
#![allow(dead_code)]
use std::path::{Path, PathBuf};

use gnucash::*;

pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub path: PathBuf,
    pub engine: Engine,
}

pub fn start(mode: SessionMode, create: bool) -> Fixture {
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

pub fn count(path: &Path, table: &str) -> i64 {
    let db = rusqlite::Connection::open(path).unwrap();
    db.query_row(&format!("select count(*) from {table}"), [], |r| r.get(0))
        .unwrap()
}

pub fn n(num: i64, denom: i64) -> Numeric {
    Numeric::new(num, denom).unwrap()
}

/// Crea Activos(placeholder):Banco y Gastos(placeholder):Comida en USD.
pub fn seed(engine: &Engine) {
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

pub fn post(book: &Book<'_, Writable>, from: &str, to: &str, cents: i64) -> Result<Guid> {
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
    Ok(book.commit_transaction(tx)?.transaction.guid())
}

/// Transacción cuadrada `from` → `to` por `cents` centavos de USD, con fecha y
/// clave de idempotencia opcional.
pub fn usd_tx<'b>(
    book: &'b Book<'_, Writable>,
    from: &str,
    to: &str,
    cents: i64,
    day: u32,
    key: &str,
) -> Result<TxBuilder<'b, Balanced>> {
    let acc = |n: &str| {
        book.account(&AccountRef::FullName(n.into()))
            .and_then(PostableAccount::try_from)
    };
    let split = |a, v| SplitInput {
        account: a,
        value: Numeric::new(v, 100).unwrap(),
        amount: None,
        memo: String::new(),
        action: String::new(),
    };
    TxBuilder::new(book.currency("USD")?, Date::new(2026, 12, day)?)
        .description(format!("tx {cents}"))
        .idempotency_key(key)
        .split(split(acc(to)?, cents))?
        .split(split(acc(from)?, -cents))?
        .balance()
}
