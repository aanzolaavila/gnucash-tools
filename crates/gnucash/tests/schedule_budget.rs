//! Transacciones programadas y presupuestos (ADR 0001), contra libros SQLite
//! reales; correr con nextest.
mod common;

use common::*;
use gnucash::*;

fn d(y: i32, m: u32, day: u32) -> Date {
    Date::new(y, m, day).unwrap()
}

fn acc<'b>(book: &'b Book<'_, Writable>, name: &str) -> Account<'b> {
    book.account(&AccountRef::FullName(name.into())).unwrap()
}

fn new_sx<'b>(
    book: &'b Book<'_, Writable>,
    occurrences: Option<u32>,
) -> Result<NewScheduledTransaction<'b>> {
    Ok(NewScheduledTransaction {
        name: "Arriendo".into(),
        recurrence: Recurrence::monthly(d(2027, 1, 31)),
        start: None,
        end: None,
        occurrences,
        enabled: true,
        auto_create: false,
        currency: book.currency("USD")?,
        description: "Pago de arriendo".into(),
        splits: vec![
            TemplateSplit {
                account: acc(book, "Gastos:Comida"),
                amount: n(125050, 100),
            },
            TemplateSplit {
                account: acc(book, "Activos:Banco"),
                amount: n(-125050, 100),
            },
        ],
    })
}

#[test]
fn scheduled_transaction_roundtrip_and_occurrences() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let guid = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let sx = b.create_scheduled_transaction(new_sx(b, Some(3))?)?;
                Ok(sx.guid())
            })
        })
        .unwrap();
    assert_eq!(count(&f.path, "schedxactions"), 1);

    f.engine
        .run(move |ctx| {
            ctx.read(|b| {
                let all = b.scheduled_transactions();
                assert_eq!(all.len(), 1);
                let sx = b.scheduled_transaction(guid)?;
                assert_eq!(sx.name(), "Arriendo");
                assert!(sx.is_enabled() && !sx.auto_create());
                assert_eq!(sx.start_date(), Some(d(2027, 1, 31)));
                assert_eq!(sx.total_occurrences(), Some(3));
                assert_eq!(sx.remaining_occurrences(), Some(3));
                assert_eq!(sx.schedule(), [Recurrence::monthly(d(2027, 1, 31))]);
                // Fin de mes: febrero se ajusta a su último día; solo 3 ocurrencias.
                assert_eq!(
                    sx.next_occurrences(10),
                    [d(2027, 1, 31), d(2027, 2, 28), d(2027, 3, 31)]
                );
                assert_eq!(sx.next_occurrences(2).len(), 2);

                let mut splits: Vec<_> = sx
                    .template_splits()
                    .into_iter()
                    .map(|s| (s.account.map(|a| a.full_name()), s.amount))
                    .collect();
                splits.sort_by_key(|s| s.0.clone());
                assert_eq!(
                    splits,
                    [
                        (Some("Activos:Banco".into()), n(-125050, 100)),
                        (Some("Gastos:Comida".into()), n(125050, 100)),
                    ]
                );
                Ok(())
            })
        })
        .unwrap();
    // La plantilla no ensucia el árbol de cuentas visible.
    let visible = f
        .engine
        .run(|ctx| ctx.read(|b| Ok(b.accounts().len())))
        .unwrap();
    assert_eq!(visible, 4);
}

#[test]
fn scheduled_transaction_validation() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let err = |mutate: fn(&mut NewScheduledTransaction<'_>)| {
        f.engine
            .run(move |ctx| {
                ctx.write(|b| {
                    let mut sx = new_sx(b, None)?;
                    mutate(&mut sx);
                    b.create_scheduled_transaction(sx).map(|_| ())
                })
            })
            .unwrap_err()
    };
    assert!(matches!(
        err(|s| s.splits[0].amount = n(1, 100)),
        Error::InvalidArgument(_)
    ));
    assert!(matches!(err(|s| s.name.clear()), Error::InvalidArgument(_)));
    assert!(matches!(
        err(|s| s.end = Some(Date::new(2026, 1, 1).unwrap())),
        Error::InvalidArgument(_)
    ));
    assert!(matches!(
        err(|s| s.occurrences = Some(0)),
        Error::InvalidArgument(_)
    ));
    assert_eq!(count(&f.path, "schedxactions"), 0);
}

#[test]
fn scheduled_transaction_with_end_date_and_no_limit() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    let (bounded, unbounded) = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let mut s = new_sx(b, None)?;
                s.recurrence = Recurrence {
                    period: PeriodType::Week,
                    multiplier: 2,
                    start: d(2027, 1, 4),
                    weekend_adjust: WeekendAdjust::None,
                };
                s.end = Some(d(2027, 2, 1));
                let a = b.create_scheduled_transaction(s)?.next_occurrences(10);
                let mut s = new_sx(b, None)?;
                s.name = "Sin fin".into();
                let u = b.create_scheduled_transaction(s)?.next_occurrences(24);
                Ok((a, u.len()))
            })
        })
        .unwrap();
    assert_eq!(bounded, [d(2027, 1, 4), d(2027, 1, 18), d(2027, 2, 1)]);
    assert_eq!(unbounded, 24);
}

#[test]
fn budget_amounts_and_actuals() {
    let f = start(SessionMode::Persistent, true);
    seed(&f.engine);
    f.engine
        .run(|ctx| {
            ctx.write(|b| {
                post(b, "Activos:Banco", "Gastos:Comida", 500)?; // 2026-12-15
                let budget = b.create_budget(NewBudget {
                    name: "Hogar 2026".into(),
                    description: "Gastos del hogar".into(),
                    num_periods: 12,
                    recurrence: Recurrence::monthly(d(2026, 1, 1)),
                })?;
                let comida = acc(b, "Gastos:Comida");
                assert_eq!(budget.amount(comida, 11)?, None);
                b.set_budget_amount(budget, comida, 11, Some(n(10000, 100)))?;
                b.set_budget_amount(budget, comida, 0, Some(n(5000, 100)))?;
                b.set_budget_amount(budget, comida, 0, None)?;
                assert!(matches!(
                    b.set_budget_amount(budget, comida, 12, Some(n(1, 1))),
                    Err(Error::InvalidArgument(_))
                ));
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(count(&f.path, "budgets"), 1);

    f.engine
        .run(|ctx| {
            ctx.read(|b| {
                let budgets = b.budgets();
                assert_eq!(budgets.len(), 1);
                let budget = b.budget(budgets[0].guid())?;
                assert_eq!(budget.name(), "Hogar 2026");
                assert_eq!(budget.description(), "Gastos del hogar");
                assert_eq!(budget.num_periods(), 12);
                assert_eq!(
                    budget.recurrence(),
                    Some(Recurrence::monthly(d(2026, 1, 1)))
                );
                assert_eq!(budget.period_dates(11)?, (d(2026, 12, 1), d(2026, 12, 31)));
                let comida = b.account(&AccountRef::FullName("Gastos:Comida".into()))?;
                let amount = budget.amount(comida, 11)?.unwrap();
                assert_eq!(amount.num() * 100, 10000 * amount.denom());
                assert_eq!(budget.amount(comida, 0)?, None);
                let actual = budget.actual(comida, 11)?;
                assert_eq!(actual.num() * 100, 500 * actual.denom());
                assert!(budget.actual(comida, 0)?.is_zero());
                Ok(())
            })
        })
        .unwrap();
}
