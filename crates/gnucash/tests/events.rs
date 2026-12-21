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
