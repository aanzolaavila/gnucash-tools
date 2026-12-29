//! Tests de integración del roadmap (ADR 0001): idempotencia, lotes atómicos,
//! consultas, conciliación… Contra libros SQLite reales; correr con nextest.
mod common;

use common::*;
use gnucash::*;

fn slot(path: &std::path::Path, name: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(path).unwrap();
    let mut q = db
        .prepare("select string_val from slots where name = ?1 order by string_val")
        .unwrap();
    q.query_map([name], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn idempotency_key_prevents_duplicates() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let create = |key: &'static str| {
        f.engine.run(move |ctx| {
            ctx.write(|b| {
                let c = b.commit_transaction(usd_tx(
                    b,
                    "Activos:Banco",
                    "Gastos:Comida",
                    500,
                    15,
                    key,
                )?)?;
                Ok((
                    c.transaction.guid(),
                    c.replayed,
                    c.transaction.idempotency_key(),
                ))
            })
        })
    };
    let (g1, replayed1, key1) = create("pedido-42").unwrap();
    let (g2, replayed2, _) = create("pedido-42").unwrap();
    assert!(!replayed1 && replayed2, "el reintento debe reconocerse");
    assert_eq!(g1, g2, "el reintento devuelve la misma transacción");
    assert_eq!(key1.as_deref(), Some("pedido-42"));
    assert_eq!(count(&f.path, "transactions"), 1);
    // La clave vive en el libro (slot KVP), no en memoria del servidor.
    assert_eq!(slot(&f.path, "gnucash-api/idempotency-key"), ["pedido-42"]);

    // Sin clave no hay deduplicación.
    create("").unwrap();
    create("").unwrap();
    assert_eq!(count(&f.path, "transactions"), 3);
}

#[test]
fn idempotency_key_reused_with_other_data_is_rejected() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                b.commit_transaction(usd_tx(b, "Activos:Banco", "Gastos:Comida", 500, 15, "k")?)
                    .map(|_| ())
            })
        })
        .unwrap();
    let err = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                b.commit_transaction(usd_tx(b, "Activos:Banco", "Gastos:Comida", 501, 15, "k")?)
                    .map(|_| ())
            })
        })
        .unwrap_err();
    assert!(
        matches!(&err, Error::FailedPrecondition(m) if m.contains("idempotency_key")),
        "{err}"
    );
    let long = "x".repeat(MAX_IDEMPOTENCY_KEY_LEN + 1);
    let err = f
        .engine
        .run(move |ctx| {
            ctx.write(|b| {
                b.commit_transaction(usd_tx(b, "Activos:Banco", "Gastos:Comida", 1, 15, &long)?)
                    .map(|_| ())
            })
        })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)), "{err}");
    assert_eq!(count(&f.path, "transactions"), 1);
}

#[test]
fn batches_are_atomic() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                b.commit_transaction(usd_tx(
                    b,
                    "Activos:Banco",
                    "Gastos:Comida",
                    700,
                    1,
                    "previa",
                )?)
                .map(|_| ())
            })
        })
        .unwrap();

    // El tercero reutiliza "previa" con otros datos: no debe crearse ninguno.
    let err = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let txs = vec![
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 100, 2, "a")?,
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 200, 3, "b")?,
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 999, 4, "previa")?,
                ];
                b.commit_batch(txs).map(|_| ())
            })
        })
        .unwrap_err();
    assert!(
        matches!(&err, Error::FailedPrecondition(m) if m.starts_with("transactions[2]: ")),
        "{err}"
    );
    assert_eq!(
        count(&f.path, "transactions"),
        1,
        "ninguna del lote se creó"
    );

    let err = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let txs = vec![
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 100, 2, "dup")?,
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 200, 3, "dup")?,
                ];
                b.commit_batch(txs).map(|_| ())
            })
        })
        .unwrap_err();
    assert!(
        matches!(&err, Error::InvalidArgument(m) if m.contains("repeated")),
        "{err}"
    );

    // Lote válido; incluye un reintento de "previa" idéntico.
    let replays = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let txs = vec![
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 100, 2, "a")?,
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 200, 3, "")?,
                    usd_tx(b, "Activos:Banco", "Gastos:Comida", 700, 1, "previa")?,
                ];
                Ok(b.commit_batch(txs)?
                    .iter()
                    .map(|c| c.replayed)
                    .collect::<Vec<_>>())
            })
        })
        .unwrap();
    assert_eq!(replays, [false, false, true]);
    assert_eq!(count(&f.path, "transactions"), 3);

    let err = f
        .engine
        .run(|ctx| ctx.write(|b| b.commit_batch(vec![]).map(|_| ())))
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Si el proceso muere a mitad de un lote, en SQL quedan las transacciones ya
/// confirmadas (ADR 0001). Reintentar el lote con sus claves crea solo el resto.
#[test]
fn retrying_an_interrupted_batch_completes_it() {
    // per-request: el reintento relee el libro del archivo, como tras reiniciar.
    let f = start(SessionMode::PerRequest, true);
    seed(&f.engine);
    // Lo que deja la caída: solo la primera del lote llegó al archivo.
    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                let tx = usd_tx(b, "Activos:Banco", "Gastos:Comida", 100, 1, "lote-1")?;
                b.commit_transaction(tx).map(|_| ())
            })
        })
        .unwrap();

    let retry = || {
        f.engine
            .run(|ctx| {
                ctx.write(|b| {
                    let txs = vec![
                        usd_tx(b, "Activos:Banco", "Gastos:Comida", 100, 1, "lote-1")?,
                        usd_tx(b, "Activos:Banco", "Gastos:Comida", 200, 2, "lote-2")?,
                        usd_tx(b, "Activos:Banco", "Gastos:Comida", 300, 3, "lote-3")?,
                    ];
                    let done = b.commit_batch(txs)?;
                    Ok(done.iter().map(|c| c.replayed).collect::<Vec<_>>())
                })
            })
            .unwrap()
    };
    assert_eq!(retry(), [true, false, false]);
    assert_eq!(retry(), [true, true, true], "repetirlo no duplica nada");
    assert_eq!(count(&f.path, "transactions"), 3);
}

fn acc<'b>(b: &'b Book<'_, Writable>, name: &str) -> Account<'b> {
    b.account(&AccountRef::FullName(name.into())).unwrap()
}

#[test]
fn account_register_and_balances() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                for (cents, day) in [(1000, 1), (250, 10), (400, 20)] {
                    b.commit_transaction(usd_tx(
                        b,
                        "Activos:Banco",
                        "Gastos:Comida",
                        cents,
                        day,
                        "",
                    )?)?;
                }
                // Transacción de 3 splits el día 10.
                let p = |n: &str| PostableAccount::try_from(acc(b, n)).unwrap();
                let s = |a, v| SplitInput {
                    account: a,
                    value: n(v, 100),
                    amount: None,
                    memo: String::new(),
                    action: String::new(),
                };
                let tx = TxBuilder::new(b.currency("USD")?, Date::new(2026, 12, 10)?)
                    .description("dividida")
                    .split(s(p("Gastos:Comida"), 100))?
                    .split(s(p("Gastos:Comida"), 200))?
                    .split(s(p("Activos:Banco"), -300))?
                    .balance()?;
                b.commit_transaction(tx)?;
                Ok(())
            })
        })
        .unwrap();

    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                let banco = acc(b, "Activos:Banco");
                let all = banco.register(None, None)?;
                let rows: Vec<_> = all
                    .entries
                    .iter()
                    .map(|e| {
                        (
                            e.transaction.post_date().unwrap().day(),
                            e.split.amount().num(),
                            e.balance.num(),
                            e.split_count,
                            e.transfer.map(|a| a.full_name()),
                        )
                    })
                    .collect();
                let comida = Some("Gastos:Comida".to_string());
                assert_eq!(rows[0], (1, -1000, -1000, 2, comida.clone()));
                assert_eq!(rows[3], (20, -400, -1950, 2, comida.clone()));
                // El día 10 hay dos transacciones; la de 3 splits no tiene contrapartida única.
                assert!(rows[1..3].iter().any(|r| r.3 == 3 && r.4.is_none()));
                assert_eq!(all.opening_balance.num(), 0);
                assert_eq!(all.closing_balance.num(), -1950);

                let mid = banco.register(
                    Some(Date::new(2026, 12, 5)?),
                    Some(Date::new(2026, 12, 15)?),
                )?;
                assert_eq!(mid.entries.len(), 2);
                assert_eq!(mid.opening_balance.num(), -1000);
                assert_eq!(mid.closing_balance.num(), -1550);

                // Saldo a una fecha: incluye los splits de ese mismo día.
                assert_eq!(
                    banco.balance_as_of(Date::new(2026, 12, 9)?, false).num(),
                    -1000
                );
                assert_eq!(
                    banco.balance_as_of(Date::new(2026, 12, 10)?, false).num(),
                    -1550
                );
                // Total del padre placeholder = saldo de su subcuenta.
                let activos = acc(b, "Activos");
                assert_eq!(activos.balance().num(), 0);
                assert_eq!(activos.total_balance().num(), -1950);
                assert_eq!(
                    activos.balance_as_of(Date::new(2026, 12, 10)?, true).num(),
                    -1550
                );
                assert_eq!(banco.cleared_balance(false).num(), 0);

                let err = banco
                    .register(
                        Some(Date::new(2026, 12, 20)?),
                        Some(Date::new(2026, 12, 1)?),
                    )
                    .unwrap_err();
                assert!(matches!(err, Error::InvalidArgument(_)));
                Ok(())
            })
        })
        .unwrap();
}

fn query(path: &std::path::Path, sql: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(path).unwrap();
    let mut q = db.prepare(sql).unwrap();
    q.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn reconcile_state_is_persisted() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let split = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let g = post(b, "Activos:Banco", "Gastos:Comida", 700)?;
                let banco = acc(b, "Activos:Banco");
                let s = b
                    .transaction(g)?
                    .splits()
                    .into_iter()
                    .find(|s| s.account() == Some(banco))
                    .unwrap();
                Ok(s.guid())
            })
        })
        .unwrap();

    f.engine
        .run(move |ctx| {
            ctx.write(|b| {
                let s = b.set_reconcile_state(split, "c".parse()?, None, false)?;
                assert_eq!(s.reconcile_state(), ReconcileState::Cleared);
                assert_eq!(acc(b, "Activos:Banco").cleared_balance(false).num(), -700);

                let d = Date::new(2026, 12, 18)?;
                let s = b.set_reconcile_state(split, ReconcileState::Reconciled, Some(d), false)?;
                assert_eq!(s.date_reconciled(), Some(d));
                let banco = acc(b, "Activos:Banco");
                assert_eq!(banco.reconciled_balance(false).num(), -700);

                // Fecha solo con "y"; "v" no se pone a mano; estados inválidos.
                let e = b
                    .set_reconcile_state(split, ReconcileState::New, Some(d), false)
                    .unwrap_err();
                assert!(matches!(e, Error::InvalidArgument(_)));
                let e = b
                    .set_reconcile_state(split, ReconcileState::Void, None, false)
                    .unwrap_err();
                assert!(matches!(e, Error::InvalidArgument(_)));
                assert!("x".parse::<ReconcileState>().is_err());
                let e = b
                    .set_reconcile_state(b.root_account().guid(), ReconcileState::New, None, false)
                    .unwrap_err();
                assert!(matches!(e, Error::NotFound(_)));
                Ok(())
            })
        })
        .unwrap();
    let states = query(
        &f.path,
        "select reconcile_state from splits order by reconcile_state",
    );
    assert_eq!(states, ["n", "y"]);
}

#[test]
fn lots_group_splits() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let (lot, splits) = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let comida = acc(b, "Gastos:Comida");
                let lot = b.create_lot(comida, "Lote 1")?;
                assert_eq!(lot.title(), "Lote 1");
                assert_eq!(lot.account(), Some(comida));
                assert!(lot.splits().is_empty() && !lot.is_closed());
                let mut splits = Vec::new();
                for (from, to, cents) in [
                    ("Activos:Banco", "Gastos:Comida", 500),
                    ("Gastos:Comida", "Activos:Banco", 500),
                ] {
                    let g = post(b, from, to, cents)?;
                    let s = b
                        .transaction(g)?
                        .splits()
                        .into_iter()
                        .find(|s| s.account() == Some(comida))
                        .unwrap();
                    splits.push(s.guid());
                }
                Ok((lot.guid(), splits))
            })
        })
        .unwrap();

    f.engine
        .run(move |ctx| {
            ctx.write(|b| {
                let l = b.add_split_to_lot(lot, splits[0])?;
                assert_eq!(l.balance().num(), 500);
                assert!(!l.is_closed());
                // Repetir es inocuo.
                b.add_split_to_lot(lot, splits[0])?;
                let l = b.add_split_to_lot(lot, splits[1])?;
                assert_eq!(l.splits().len(), 2);
                assert!(l.balance().is_zero() && l.is_closed());
                assert_eq!(b.split(splits[0])?.lot(), Some(l));
                assert_eq!(acc(b, "Gastos:Comida").lots(), [l]);
                assert!(acc(b, "Activos:Banco").lots().is_empty());

                // Un split de otra cuenta no entra al lote.
                let banco = acc(b, "Activos:Banco");
                let other = banco.splits()[0].guid();
                let e = b.add_split_to_lot(lot, other).unwrap_err();
                assert!(matches!(e, Error::FailedPrecondition(_)));
                let e = b.add_split_to_lot(other, splits[0]).unwrap_err();
                assert!(matches!(e, Error::NotFound(_)));
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(count(&f.path, "lots"), 1);
    let lot_guid = lot.to_string();
    assert_eq!(
        query(
            &f.path,
            "select lot_guid from splits where lot_guid is not null"
        ),
        [lot_guid.clone(), lot_guid]
    );
}

/// Activa "días hasta solo lectura" (propiedades del libro) directamente en el
/// archivo, como lo guarda la GUI.
fn set_auto_read_only_days(path: &std::path::Path, days: f64) {
    let (a, b) = ("1".repeat(32), "2".repeat(32));
    let key = "options/Accounts/Day Threshold for Read-Only Transactions (red line)";
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute(
        "insert into slots(obj_guid, name, slot_type, guid_val)
         select guid, 'options', 9, ?1 from books",
        [&a],
    )
    .unwrap();
    db.execute(
        "insert into slots(obj_guid, name, slot_type, guid_val)
         values (?1, 'options/Accounts', 9, ?2)",
        [&a, &b],
    )
    .unwrap();
    db.execute(
        "insert into slots(obj_guid, name, slot_type, double_val) values (?1, ?2, 2, ?3)",
        rusqlite::params![b, key, days],
    )
    .unwrap();
}

#[test]
fn auto_read_only_threshold_blocks_reconcile_lots_and_delete() {
    // per-request: cada operación relee el libro, y con él el umbral.
    let f = start(SessionMode::PerRequest, true);
    seed(&f.engine);
    let (tx, split, lot) = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let leg = |name: &str, cents| -> Result<SplitInput<'_>> {
                    Ok(SplitInput {
                        account: PostableAccount::try_from(acc(b, name))?,
                        value: n(cents, 100),
                        amount: None,
                        memo: String::new(),
                        action: String::new(),
                    })
                };
                let tx = TxBuilder::new(b.currency("USD")?, Date::new(2020, 1, 1)?)
                    .split(leg("Gastos:Comida", 500)?)?
                    .split(leg("Activos:Banco", -500)?)?
                    .balance()?;
                let t = b.commit_transaction(tx)?.transaction;
                let s = t.splits()[0];
                let lot = b.create_lot(s.account().unwrap(), "Lote")?;
                Ok((t.guid(), s.guid(), lot.guid()))
            })
        })
        .unwrap();
    // Sin umbral, la transacción vieja se puede conciliar.
    f.engine
        .run(move |ctx| {
            ctx.write(|b| {
                b.set_reconcile_state(split, ReconcileState::Cleared, None, false)
                    .map(|_| ())
            })
        })
        .unwrap();

    set_auto_read_only_days(&f.path, 30.0);
    let errors = f
        .engine
        .run(move |ctx| {
            ctx.write(|b| {
                assert!(b.auto_read_only_before().is_some());
                Ok([
                    b.set_reconcile_state(split, ReconcileState::New, None, false)
                        .err(),
                    b.add_split_to_lot(lot, split).err(),
                    b.delete_transaction(tx).err(),
                ])
            })
        })
        .unwrap();
    for e in errors {
        assert!(
            matches!(&e, Some(Error::FailedPrecondition(m)) if m.contains("auto-read-only")),
            "{e:?}"
        );
    }
    assert_eq!(count(&f.path, "transactions"), 1);
    assert_eq!(
        query(
            &f.path,
            "select reconcile_state from splits order by reconcile_state"
        ),
        ["c", "n"]
    );
}
