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
