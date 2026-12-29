//! Copia del libro antes de la primera modificación (ADR 0006), contra libros
//! reales; correr con nextest.
mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use gnucash::*;

/// Archivos de la carpeta del libro que no son el libro ni los logs del motor.
fn backups(book: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(book.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p != book && p.extension().is_none_or(|e| e != "log"))
        .collect();
    v.sort();
    v
}

fn spend(engine: &Engine, cents: i64) -> Result<Guid> {
    engine.run(move |ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", cents)))
}

/// `book-AAAAMMDD-HHMMSS.gnucash`
fn assert_dated_name(p: &Path) {
    let name = p.file_name().unwrap().to_str().unwrap();
    let stamp = name
        .strip_prefix("book-")
        .and_then(|n| n.strip_suffix(".gnucash"))
        .unwrap_or_else(|| panic!("{name}"));
    let (date, time) = stamp.split_once('-').unwrap();
    assert_eq!((date.len(), time.len()), (8, 6), "{name}");
    assert!(
        (date.to_owned() + time).bytes().all(|b| b.is_ascii_digit()),
        "{name}"
    );
}

/// Crea el libro en otro proceso (el motor solo arranca una vez en cada uno) y
/// lo abre aquí en modo persistente, como un servidor que se reinicia.
fn reopen_persistent(test: &str, scheme: &str) -> Option<(tempfile::TempDir, PathBuf, Engine)> {
    const VAR: &str = "GNUCASH_TEST_CREATE_BOOK";
    let config = |path: &Path| EngineConfig::new(format!("{scheme}://{}", path.display()));
    if let Some(path) = std::env::var_os(VAR) {
        let mut cfg = config(Path::new(&path));
        cfg.create_if_missing = true;
        seed(&Engine::start(cfg).unwrap());
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.gnucash");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(VAR, &path)
        .status()
        .unwrap();
    assert!(status.success());
    let engine = Engine::start(config(&path)).unwrap();
    Some((dir, path, engine))
}

#[test]
fn one_backup_right_before_the_first_change() {
    let Some((_dir, path, engine)) =
        reopen_persistent("one_backup_right_before_the_first_change", "sqlite3")
    else {
        return;
    };
    assert_eq!(backups(&path), [] as [PathBuf; 0], "crear o abrir no copia");

    engine
        .run(|ctx| ctx.read(|b| Ok(b.accounts().len())))
        .unwrap();
    let rejected = engine.run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos", 1)));
    assert!(rejected.is_err());
    assert_eq!(
        backups(&path),
        [] as [PathBuf; 0],
        "leer o ser rechazado no copia"
    );

    spend(&engine, 100).unwrap();
    let made = backups(&path);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_dated_name(&made[0]);
    assert_eq!(count(&path, "transactions"), 1);
    assert_eq!(count(&made[0], "transactions"), 0, "es el estado anterior");
    assert_eq!(count(&made[0], "accounts"), 6);
    assert_eq!(count(&path, "gnclock"), 1);
    assert_eq!(count(&made[0], "gnclock"), 0, "la copia no queda bloqueada");

    spend(&engine, 200).unwrap();
    assert_eq!(backups(&path), made, "una sola copia por apertura");
}

#[test]
fn a_failed_backup_blocks_the_change() {
    let Some((dir, path, engine)) =
        reopen_persistent("a_failed_backup_blocks_the_change", "sqlite3")
    else {
        return;
    };
    // El motor conserva el archivo abierto, pero ya no se puede copiar.
    let moved = dir.path().join("movido.log");
    std::fs::rename(&path, &moved).unwrap();
    let e = spend(&engine, 100).unwrap_err();
    assert!(
        matches!(&e, Error::FailedPrecondition(m) if m.contains("nothing was changed")),
        "{e:?}"
    );
    assert_eq!(count(&moved, "transactions"), 0);
    assert_eq!(
        backups(&path),
        [] as [PathBuf; 0],
        "no deja copias a medias"
    );

    std::fs::rename(&moved, &path).unwrap();
    spend(&engine, 100).unwrap();
    assert_eq!(count(&path, "transactions"), 1);
    assert_eq!(backups(&path).len(), 1, "la copia seguía pendiente");
}

#[test]
fn xml_books_are_backed_up_too() {
    let Some((_dir, path, engine)) = reopen_persistent("xml_books_are_backed_up_too", "xml") else {
        return;
    };
    let ours = || -> Vec<_> {
        backups(&path) // sin las que hace GnuCash: book.gnucash.<fecha>.gnucash
            .into_iter()
            .filter(|p| !p.to_str().unwrap().contains("book.gnucash."))
            .collect()
    };
    let before = std::fs::read(&path).unwrap();
    assert_eq!(ours().len(), 0);
    spend(&engine, 100).unwrap();
    spend(&engine, 200).unwrap();
    let made = ours();
    assert_eq!(made.len(), 1, "{made:?}");
    assert_dated_name(&made[0]);
    assert_eq!(std::fs::read(&made[0]).unwrap(), before);
}

/// Toda operación que modifica el libro hace la copia. En `per-request` cada
/// escritura abre el libro, así que cada una debe dejar exactamente una.
#[test]
fn every_kind_of_change_is_backed_up() {
    let f = start(SessionMode::PerRequest, true);
    seed(&f.engine);
    assert_eq!(
        backups(&f.path).len(),
        0,
        "un libro nuevo no tiene anterior"
    );

    fn acc<'b>(b: &'b Book<'_, Writable>, name: &str) -> Result<Account<'b>> {
        b.account(&AccountRef::FullName(name.into()))
    }
    fn postable<'b>(b: &'b Book<'_, Writable>, name: &str) -> Result<PostableAccount<'b>> {
        acc(b, name).and_then(PostableAccount::try_from)
    }
    fn account(b: &Book<'_, Writable>, name: &str, account_type: AccountType) -> Result<()> {
        b.create_account(NewAccount {
            name: name.into(),
            account_type,
            commodity: b.currency("USD")?.commodity(),
            parent: None,
            code: String::new(),
            description: String::new(),
            placeholder: false,
        })
        .map(drop)
    }
    fn party<'b>(b: &'b Book<'_, Writable>) -> Result<NewParty<'b>> {
        Ok(NewParty {
            id: String::new(),
            name: "ACME".into(),
            currency: b.currency("USD")?,
            notes: String::new(),
            email: String::new(),
        })
    }
    fn budget<'b>(b: &'b Book<'_, Writable>) -> Budget<'b> {
        b.budgets()[0]
    }
    fn day() -> Date {
        Date::new(2026, 12, 15).unwrap()
    }

    let tx: Arc<Mutex<Option<Guid>>> = Arc::default();
    let (created, used, deleted) = (tx.clone(), tx.clone(), tx);
    let split = move |b: &Book<'_, Writable>| -> Result<Guid> {
        let t = b.transaction(used.lock().unwrap().unwrap())?;
        let food = acc(b, "Gastos:Comida")?;
        let s = t.splits().into_iter().find(|s| s.account() == Some(food));
        Ok(s.unwrap().guid())
    };
    let lot_split = split.clone();

    type Change = Box<dyn FnOnce(&mut Book<'_, Writable>) -> Result<()> + Send>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "create_account",
            Box::new(|b| account(b, "CxC", AccountType::Receivable)),
        ),
        (
            "create_account 2",
            Box::new(|b| account(b, "Ventas", AccountType::Income)),
        ),
        (
            "commit_transaction",
            Box::new(move |b| {
                let g = post(b, "Activos:Banco", "Gastos:Comida", 100)?;
                *created.lock().unwrap() = Some(g);
                Ok(())
            }),
        ),
        (
            "commit_batch",
            Box::new(|b| {
                let txs = (1..=3)
                    .map(|i| usd_tx(b, "Activos:Banco", "Gastos:Comida", i, 1, ""))
                    .collect::<Result<_>>()?;
                b.commit_batch(txs).map(drop)
            }),
        ),
        (
            "add_price",
            Box::new(|b| {
                b.add_price(NewPrice {
                    commodity: b.currency("EUR")?.commodity(),
                    currency: b.currency("USD")?,
                    date: day(),
                    value: n(108, 100),
                    price_type: PriceType::Last,
                    replace_existing: false,
                })
                .map(drop)
            }),
        ),
        (
            "set_reconcile_state",
            Box::new(move |b| {
                b.set_reconcile_state(split(b)?, ReconcileState::Cleared, None, false)
                    .map(drop)
            }),
        ),
        (
            "create_lot",
            Box::new(|b| b.create_lot(acc(b, "Gastos:Comida")?, "Lote").map(drop)),
        ),
        (
            "add_split_to_lot",
            Box::new(move |b| {
                let lot = acc(b, "Gastos:Comida")?.lots()[0].guid();
                b.add_split_to_lot(lot, lot_split(b)?).map(drop)
            }),
        ),
        (
            "delete_transaction",
            Box::new(move |b| b.delete_transaction(deleted.lock().unwrap().unwrap())),
        ),
        (
            "create_scheduled_transaction",
            Box::new(|b| {
                let leg = |name, v| -> Result<_> {
                    Ok(TemplateSplit {
                        account: acc(b, name)?,
                        amount: n(v, 100),
                    })
                };
                b.create_scheduled_transaction(NewScheduledTransaction {
                    name: "Arriendo".into(),
                    recurrence: Recurrence::monthly(day()),
                    start: None,
                    end: None,
                    occurrences: None,
                    enabled: true,
                    auto_create: false,
                    currency: b.currency("USD")?,
                    description: String::new(),
                    splits: vec![leg("Gastos:Comida", 100)?, leg("Activos:Banco", -100)?],
                })
                .map(drop)
            }),
        ),
        (
            "create_budget",
            Box::new(|b| {
                b.create_budget(NewBudget {
                    name: "Hogar".into(),
                    description: String::new(),
                    num_periods: 12,
                    recurrence: Recurrence::monthly(day()),
                })
                .map(drop)
            }),
        ),
        (
            "set_budget_amount",
            Box::new(|b| {
                b.set_budget_amount(budget(b), acc(b, "Gastos:Comida")?, 0, Some(n(1, 1)))
            }),
        ),
        (
            "create_customer",
            Box::new(|b| b.create_customer(party(b)?).map(drop)),
        ),
        (
            "create_vendor",
            Box::new(|b| b.create_vendor(party(b)?).map(drop)),
        ),
        (
            "create_invoice",
            Box::new(|b| {
                b.create_invoice(NewInvoice {
                    id: String::new(),
                    owner: b.customers()[0].into(),
                    currency: None,
                    date_opened: day(),
                    notes: String::new(),
                })
                .map(drop)
            }),
        ),
        (
            "add_invoice_entry",
            Box::new(|b| {
                b.add_invoice_entry(
                    b.invoices()[0],
                    NewEntry {
                        date: day(),
                        description: "servicio".into(),
                        action: String::new(),
                        quantity: n(1, 1),
                        price: n(100, 1),
                        account: postable(b, "Ventas")?,
                    },
                )
                .map(drop)
            }),
        ),
        (
            "post_invoice",
            Box::new(|b| {
                b.post_invoice(
                    b.invoices()[0],
                    PostInvoice {
                        account: postable(b, "CxC")?,
                        post_date: day(),
                        due_date: day(),
                        memo: String::new(),
                        accumulate_splits: true,
                    },
                )
                .map(drop)
            }),
        ),
        (
            "apply_payment",
            Box::new(|b| {
                b.apply_payment(NewPayment {
                    owner: b.customers()[0].into(),
                    posted_account: postable(b, "CxC")?,
                    transfer_account: postable(b, "Activos:Banco")?,
                    amount: n(100, 1),
                    date: day(),
                    memo: String::new(),
                    num: String::new(),
                })
                .map(drop)
            }),
        ),
    ];
    let mut expected = 0;
    for (name, change) in changes {
        f.engine
            .run(move |ctx| ctx.write(change))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        expected += 1;
        assert_eq!(backups(&f.path).len(), expected, "{name}");
    }

    // Repetir una clave de idempotencia devuelve la existente: no modifica nada.
    let keyed = || {
        f.engine.run(|ctx| {
            ctx.write(|b| {
                let tx = usd_tx(b, "Activos:Banco", "Gastos:Comida", 7, 1, "clave")?;
                Ok(b.commit_transaction(tx)?.replayed)
            })
        })
    };
    assert_eq!(keyed(), Ok(false));
    assert_eq!(keyed(), Ok(true));
    assert_eq!(backups(&f.path).len(), expected + 1);
}
