//! Eventos del motor: crear una transacción publica su evento.
mod common;

use common::*;
use gnucash::*;

#[test]
fn creating_a_transaction_emits_events() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let mut rx = f.engine.subscribe();
    let guid = f
        .engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 1200)))
        .unwrap();

    let mut events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        events.push(ev);
    }
    let trans: Vec<_> = events
        .iter()
        .filter(|e| e.entity_type == "Trans" && e.guid == guid)
        .map(|e| e.kind)
        .collect();
    assert!(trans.contains(&EventKind::Create), "events: {events:?}");
    assert!(
        events
            .iter()
            .any(|e| e.entity_type == "Account" && e.kind == EventKind::Modify),
        "events: {events:?}"
    );
}

#[test]
fn closing_the_engine_closes_subscriptions() {
    let f = start(SessionMode::Persistent, true);
    let mut rx = f.engine.subscribe();
    drop(f.engine);
    // Puede haber eventos del cierre en cola; tras ellos el canal está cerrado.
    let end = loop {
        match rx.try_recv() {
            Ok(_) => continue,
            Err(e) => break e,
        }
    };
    assert_eq!(end, tokio::sync::broadcast::error::TryRecvError::Closed);
}

/// En per-request cada operación carga y destruye el libro: solo deben
/// publicarse los eventos de la operación, no los de esa carga.
fn per_request_publishes_only_real_changes(engine: &Engine) {
    seed(engine);
    let first = engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 1200)))
        .unwrap();
    let mut rx = engine.subscribe();

    engine
        .run(move |ctx| ctx.read(|b| b.transaction(first).map(|t| t.splits().len())))
        .unwrap();
    assert_eq!(
        rx.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty),
        "una lectura no publica eventos"
    );

    let second = engine
        .run(|ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", 300)))
        .unwrap();
    engine
        .run(move |ctx| ctx.write(|b| b.delete_transaction(second)))
        .unwrap();
    let mut trans = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(e) => {
                assert_ne!(e.entity_type, "Commodity", "evento de la carga: {e:?}");
                assert_ne!(e.guid, first, "transacción que nadie tocó: {e:?}");
                if e.entity_type == "Trans" {
                    trans.push((e.guid, e.kind));
                }
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
            Err(e) => panic!("{e}"), // Lagged: demasiados eventos
        }
    }
    let count = |k| trans.iter().filter(|e| **e == (second, k)).count();
    assert_eq!(count(EventKind::Create), 1, "{trans:?}");
    assert_eq!(count(EventKind::Destroy), 1, "{trans:?}");
}

#[test]
fn per_request_sqlite_publishes_only_real_changes() {
    let f = start(SessionMode::PerRequest, true);
    per_request_publishes_only_real_changes(&f.engine);
}

#[test]
fn per_request_xml_publishes_only_real_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.gnucash");
    let mut cfg = EngineConfig::new(format!("xml://{}", path.display()));
    cfg.create_if_missing = true;
    cfg.mode = SessionMode::PerRequest;
    per_request_publishes_only_real_changes(&Engine::start(cfg).unwrap());
}
