//! Condiciones de la GUI de GnuCash que replica el API. Cada test cita la regla
//! del ADR 0005 (G1–G9: errores de la GUI; C1–C4: confirmaciones).
//!
//! Lo que solo se puede configurar desde la GUI (acciones, fracción mínima de
//! una cuenta) se prepara en el archivo SQLite, y se usa el modo per-request
//! para que cada operación relea el libro.
mod common;

use common::*;
use gnucash::*;

fn d(y: i32, m: u32, day: u32) -> Date {
    Date::new(y, m, day).unwrap()
}

fn acc<'b>(b: &'b Book<'_, Writable>, name: &str) -> Account<'b> {
    b.account(&AccountRef::FullName(name.into())).unwrap()
}

fn postable<'b>(b: &'b Book<'_, Writable>, name: &str) -> PostableAccount<'b> {
    acc(b, name).try_into().unwrap()
}

fn sql(f: &Fixture, statement: &str) {
    let changed = rusqlite::Connection::open(&f.path)
        .unwrap()
        .execute(statement, [])
        .unwrap();
    assert_eq!(changed, 1, "{statement}");
}

/// Ejecuta una escritura en el hilo del motor.
fn write<T: Send + 'static>(
    f: &Fixture,
    op: impl FnOnce(&mut Book<'_, Writable>) -> Result<T> + Send + 'static,
) -> Result<T> {
    f.engine.run(move |ctx| ctx.write(op))
}

fn new_account<'b>(
    name: &str,
    account_type: AccountType,
    commodity: Commodity<'b>,
) -> NewAccount<'b> {
    NewAccount {
        name: name.into(),
        account_type,
        commodity,
        parent: None,
        code: String::new(),
        description: String::new(),
        placeholder: false,
    }
}

/// `seed`, una acción (NASDAQ:AAPL, 1/10000) y una cuenta de primer nivel en
/// USD por cada tipo que admite moneda, con el nombre canónico del tipo.
fn fixture() -> Fixture {
    let f = start(SessionMode::PerRequest, true);
    seed(&f.engine);
    sql(
        &f,
        "insert into commodities(guid, namespace, mnemonic, fullname, cusip, fraction, quote_flag)
         values ('0123456789abcdef0123456789abcdef', 'NASDAQ', 'AAPL', 'Apple', '', 10000, 0)",
    );
    write(&f, |b| {
        use AccountType::*;
        let usd = b.currency("USD")?.commodity();
        for t in [
            Bank, Cash, Asset, Credit, Liability, Income, Expense, Equity, Receivable, Payable,
            Trading,
        ] {
            b.create_account(new_account(t.as_str(), t, usd))?;
        }
        let eur = b.currency("EUR")?.commodity();
        b.create_account(new_account("INCOME_EUR", Income, eur))?;
        b.create_account(new_account("BANK_EUR", Bank, eur))?;
        Ok(())
    })
    .unwrap();
    f
}

fn leg(account: PostableAccount<'_>, value: Numeric, amount: Option<Numeric>) -> SplitInput<'_> {
    SplitInput {
        account,
        value,
        amount,
        memo: String::new(),
        action: String::new(),
    }
}

// ---------------------------------------------------------------- cuentas

#[test]
fn g1_deprecated_currency_type_is_not_offered() {
    let f = fixture();
    let before = count(&f.path, "accounts");
    let e = write(&f, |b| {
        let usd = b.currency("USD")?.commodity();
        b.create_account(new_account("Vieja", AccountType::Currency, usd))
            .map(|_| ())
    })
    .unwrap_err();
    assert!(
        matches!(&e, Error::InvalidArgument(m) if m.contains("deprecated")),
        "{e}"
    );
    assert_eq!(count(&f.path, "accounts"), before);
}

#[test]
fn g2_commodity_must_match_the_account_type() {
    let f = fixture();
    let before = count(&f.path, "accounts");
    write(&f, |b| {
        use AccountType::*;
        let usd = b.currency("USD")?.commodity();
        let aapl = b.commodity("NASDAQ", "AAPL")?;
        let bad = [
            (Stock, usd),
            (Mutual, usd),
            (Bank, aapl),
            (Asset, aapl),
            (Income, aapl),
            (Equity, aapl),
            (Receivable, aapl),
        ];
        for (t, c) in bad {
            let e = b.create_account(new_account("X", t, c)).unwrap_err();
            assert!(
                matches!(&e, Error::InvalidArgument(m) if m.contains("commodity")),
                "{t:?}: {e}"
            );
        }
        for (name, t, c) in [
            ("Acción", Stock, aapl),
            ("Fondo", Mutual, aapl),
            // Trading admite cualquier commodity.
            ("Trading acción", Trading, aapl),
        ] {
            b.create_account(new_account(name, t, c))?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "accounts"), before + 3);
}

// ---------------------------------------------------------------- transacciones

#[test]
fn g3_post_date_must_be_in_the_register_range() {
    let f = fixture();
    let post_on = |date: Date| {
        write(&f, move |b| {
            let tx = TxBuilder::new(b.currency("USD")?, date)
                .split(leg(postable(b, "EXPENSE"), n(100, 100), None))?
                .split(leg(postable(b, "BANK"), n(-100, 100), None))?
                .balance()?;
            Ok(b.commit_transaction(tx)?.transaction.post_date())
        })
    };
    let e = post_on(d(1399, 12, 31)).unwrap_err();
    assert!(
        matches!(&e, Error::InvalidArgument(m) if m.contains("1400")),
        "{e}"
    );
    assert_eq!(count(&f.path, "transactions"), 0);
    for ok in [d(1400, 1, 1), d(9999, 12, 31)] {
        assert_eq!(post_on(ok).unwrap(), Some(ok));
    }
}

/// Fija la "fracción mínima" de una cuenta, como en su diálogo de edición.
fn set_fraction(f: &Fixture, account: &str, fraction: i64) {
    sql(
        f,
        &format!(
            "update accounts set commodity_scu = {fraction}, non_std_scu = 1 where name = '{account}'"
        ),
    );
}

#[test]
fn g4_amounts_must_fit_the_account_fraction() {
    let f = fixture();
    set_fraction(&f, "BANK", 1); // solo unidades enteras
    set_fraction(&f, "BANK_EUR", 1000); // más fina que el centavo
    let pay = |cents: i64| {
        write(&f, move |b| {
            let tx = TxBuilder::new(b.currency("USD")?, d(2026, 12, 15))
                .split(leg(postable(b, "EXPENSE"), n(cents, 100), None))?
                .split(leg(postable(b, "BANK"), n(-cents, 100), None))?
                .balance()?;
            let t = b.commit_transaction(tx)?.transaction;
            assert_eq!(t.splits().len(), 2, "sin splits de descuadre");
            Ok(acc(b, "BANK").balance())
        })
    };
    // El motor redondearía 10.50 a 11 en silencio.
    let e = pay(1050).unwrap_err();
    assert!(
        matches!(&e, Error::InvalidArgument(m)
            if m.starts_with("splits[1].amount: ") && m.contains("1/1)")),
        "{e}"
    );
    assert_eq!(count(&f.path, "transactions"), 0);
    let balance = pay(1200).unwrap();
    assert_eq!(balance.num(), -12 * balance.denom());

    // Una fracción más fina admite más decimales que la moneda.
    let eur = |amount: Numeric| {
        write(&f, move |b| {
            let tx = TxBuilder::new(b.currency("USD")?, d(2026, 12, 15))
                .split(leg(postable(b, "BANK_EUR"), n(1000, 100), Some(amount)))?
                .split(leg(postable(b, "EXPENSE"), n(-1000, 100), None))?
                .balance()?;
            b.commit_transaction(tx)?;
            Ok(acc(b, "BANK_EUR").balance())
        })
    };
    assert_eq!(eur(n(9215, 1000)).unwrap(), n(9215, 1000));
    assert!(matches!(
        eur(n(92155, 10000)),
        Err(Error::InvalidArgument(_))
    ));
}

// ---------------------------------------------------------------- facturas y pagos

/// Factura sin publicar de un cliente o un proveedor nuevo.
fn invoice<'b>(b: &'b Book<'_, Writable>, customer: bool) -> Result<Invoice<'b>> {
    let party = NewParty {
        id: String::new(),
        name: "ACME".into(),
        currency: b.currency("USD")?,
        notes: String::new(),
        email: String::new(),
    };
    let owner: Owner<'_> = if customer {
        b.create_customer(party)?.into()
    } else {
        b.create_vendor(party)?.into()
    };
    b.create_invoice(NewInvoice {
        id: String::new(),
        owner,
        currency: None,
        date_opened: d(2026, 12, 1),
        notes: String::new(),
    })
}

fn entry<'b>(b: &'b Book<'_, Writable>, account: &str) -> NewEntry<'b> {
    NewEntry {
        date: d(2026, 12, 1),
        description: "línea".into(),
        action: String::new(),
        quantity: n(1, 1),
        price: n(5000, 100),
        account: postable(b, account),
    }
}

fn posting<'b>(b: &'b Book<'_, Writable>, account: &str) -> PostInvoice<'b> {
    PostInvoice {
        account: postable(b, account),
        post_date: d(2026, 12, 2),
        due_date: d(2026, 12, 30),
        memo: String::new(),
        accumulate_splits: false,
    }
}

#[test]
fn g5_invoice_entries_accept_the_accounts_the_gui_offers() {
    let f = fixture();
    write(&f, |b| {
        let common = ["ASSET", "LIABILITY", "CREDIT"];
        let never = ["BANK", "CASH", "EQUITY", "RECEIVABLE", "PAYABLE", "TRADING"];
        for (customer, own, other) in [(true, "INCOME", "EXPENSE"), (false, "EXPENSE", "INCOME")] {
            let inv = invoice(b, customer)?;
            for name in common.into_iter().chain([own]) {
                let en = b.add_invoice_entry(inv, entry(b, name))?;
                assert_eq!(en.account(), Some(acc(b, name)));
            }
            for name in never.into_iter().chain([other]) {
                let e = b.add_invoice_entry(inv, entry(b, name)).unwrap_err();
                assert!(
                    matches!(&e, Error::InvalidArgument(m) if m.contains(name)),
                    "customer={customer} {name}: {e}"
                );
            }
            assert_eq!(inv.entries().len(), 4);
            // Las cuentas que no son de ingreso o gasto también se publican.
            let ar_ap = if customer { "RECEIVABLE" } else { "PAYABLE" };
            let t = b.post_invoice(inv, posting(b, ar_ap))?;
            assert_eq!(t.splits().len(), 5);
            assert_eq!(inv.balance_due(), Some(n(20000, 100)));
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn g6_foreign_currency_entries_are_rejected() {
    let f = fixture();
    let guid = write(&f, |b| {
        let inv = invoice(b, true)?;
        let e = b
            .add_invoice_entry(inv, entry(b, "INCOME_EUR"))
            .unwrap_err();
        assert!(
            matches!(&e, Error::InvalidArgument(m) if m.contains("must be in USD")),
            "{e}"
        );
        assert!(inv.entries().is_empty());
        b.add_invoice_entry(inv, entry(b, "INCOME"))?;
        Ok(inv.guid())
    })
    .unwrap();

    // Una línea así sí puede venir de la GUI: publicarla exige un tipo de cambio.
    sql(
        &f,
        "update entries set i_acct = (select guid from accounts where name = 'INCOME_EUR')",
    );
    let e = write(&f, move |b| {
        let inv = b.invoice(guid)?;
        assert_eq!(inv.entries()[0].account(), Some(acc(b, "INCOME_EUR")));
        b.post_invoice(inv, posting(b, "RECEIVABLE")).map(|_| ())
    })
    .unwrap_err();
    assert!(
        matches!(&e, Error::FailedPrecondition(m) if m.contains("exchange rate")),
        "{e}"
    );
    // No quedó nada a medias: ni transacción, ni lote, ni marca de publicada.
    assert_eq!(count(&f.path, "transactions"), 0);
    assert_eq!(count(&f.path, "lots"), 0);
    let posted = write(&f, move |b| Ok(b.invoice(guid)?.is_posted())).unwrap();
    assert!(!posted);
}

#[test]
fn g4_payments_must_fit_the_account_fraction() {
    let f = fixture();
    set_fraction(&f, "BANK", 1);
    write(&f, |b| {
        let inv = invoice(b, true)?;
        b.add_invoice_entry(inv, entry(b, "INCOME"))?;
        b.post_invoice(inv, posting(b, "RECEIVABLE"))?;
        let owner = inv.owner().unwrap();
        let pay = |cents| NewPayment {
            owner,
            posted_account: postable(b, "RECEIVABLE"),
            transfer_account: postable(b, "BANK"),
            amount: n(cents, 100),
            date: d(2026, 12, 10),
            memo: String::new(),
            num: String::new(),
        };
        let e = b.apply_payment(pay(1050)).unwrap_err();
        assert!(
            matches!(&e, Error::InvalidArgument(m) if m.starts_with("amount: ") && m.contains("BANK")),
            "{e}"
        );
        assert_eq!(inv.balance_due(), Some(n(5000, 100)));
        b.apply_payment(pay(1000))?;
        assert_eq!(inv.balance_due(), Some(n(4000, 100)));
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------- transacciones programadas

fn new_sx<'b>(
    b: &'b Book<'_, Writable>,
    name: &str,
    accounts: [&str; 2],
) -> Result<NewScheduledTransaction<'b>> {
    Ok(NewScheduledTransaction {
        name: name.into(),
        recurrence: Recurrence::monthly(d(2027, 1, 15)),
        start: None,
        end: None,
        occurrences: None,
        enabled: true,
        auto_create: false,
        currency: b.currency("USD")?,
        description: String::new(),
        splits: vec![
            TemplateSplit {
                account: acc(b, accounts[0]),
                amount: n(100, 1),
            },
            TemplateSplit {
                account: acc(b, accounts[1]),
                amount: n(-100, 1),
            },
        ],
    })
}

#[test]
fn g7_auto_create_needs_a_single_commodity() {
    let f = fixture();
    write(&f, |b| {
        let mut mixed = new_sx(b, "Mixta", ["BANK_EUR", "BANK"])?;
        mixed.auto_create = true;
        let e = b.create_scheduled_transaction(mixed.clone()).unwrap_err();
        assert!(
            matches!(&e, Error::InvalidArgument(m) if m.contains("auto_create")),
            "{e}"
        );
        // Sin creación automática la GUI sí la admite.
        mixed.auto_create = false;
        b.create_scheduled_transaction(mixed)?;
        let mut single = new_sx(b, "Una moneda", ["EXPENSE", "BANK"])?;
        single.auto_create = true;
        assert!(b.create_scheduled_transaction(single)?.auto_create());
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "schedxactions"), 2);
}

#[test]
fn g8_scheduled_transaction_limits() {
    let f = fixture();
    write(&f, |b| {
        use PeriodType::*;
        let mut created = 0;
        let mut attempt = |occurrences, period, multiplier| {
            created += 1;
            let mut sx = new_sx(b, &format!("SX {created}"), ["EXPENSE", "BANK"])?;
            sx.occurrences = occurrences;
            sx.recurrence.period = period;
            sx.recurrence.multiplier = multiplier;
            b.create_scheduled_transaction(sx).map(|_| ())
        };
        attempt(Some(1000), Month, 1)?;
        assert!(matches!(
            attempt(Some(1001), Month, 1),
            Err(Error::InvalidArgument(_))
        ));
        // Los años se editan como meses: 8 años = 96 meses.
        for (period, max) in [(Day, 731), (Week, 100), (Month, 100), (Year, 8)] {
            attempt(None, period, max)?;
            let e = attempt(None, period, max + 1).unwrap_err();
            assert!(
                matches!(&e, Error::InvalidArgument(m) if m.contains(&format!("<= {max}"))),
                "{period:?}: {e}"
            );
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "schedxactions"), 5);
}

#[test]
fn c3_scheduled_transaction_names_are_unique() {
    let f = fixture();
    write(&f, |b| {
        b.create_scheduled_transaction(new_sx(b, "Arriendo", ["EXPENSE", "BANK"])?)?;
        let e = b
            .create_scheduled_transaction(new_sx(b, "Arriendo", ["EXPENSE", "BANK"])?)
            .unwrap_err();
        assert!(matches!(e, Error::AlreadyExists(_)), "{e}");
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "schedxactions"), 1);
}

#[test]
fn c4_scheduled_transactions_that_never_run_are_rejected() {
    let f = fixture();
    write(&f, |b| {
        // Mensual el día 15, pero termina antes del primero que le toca.
        let mut sx = new_sx(b, "Nunca", ["EXPENSE", "BANK"])?;
        sx.start = Some(d(2027, 1, 16));
        sx.end = Some(d(2027, 2, 14));
        let e = b.create_scheduled_transaction(sx.clone()).unwrap_err();
        assert!(
            matches!(&e, Error::InvalidArgument(m) if m.contains("never run")),
            "{e}"
        );
        // Una sola vez, en una fecha anterior al inicio.
        let mut once = new_sx(b, "Nunca", ["EXPENSE", "BANK"])?;
        once.recurrence.period = PeriodType::Once;
        once.start = Some(d(2027, 1, 16));
        assert!(matches!(
            b.create_scheduled_transaction(once.clone()),
            Err(Error::InvalidArgument(_))
        ));
        // En los bordes exactos sí ocurre.
        sx.end = Some(d(2027, 2, 15));
        let sx = b.create_scheduled_transaction(sx)?;
        assert_eq!(sx.next_occurrences(5), [d(2027, 2, 15)]);
        once.name = "Una vez".into();
        once.start = None;
        let once = b.create_scheduled_transaction(once)?;
        assert_eq!(once.next_occurrences(5), [d(2027, 1, 15)]);
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "schedxactions"), 2);
}

// ---------------------------------------------------------------- presupuestos

#[test]
fn g8_budget_limits() {
    let f = fixture();
    write(&f, |b| {
        let attempt = |num_periods, multiplier| {
            let mut recurrence = Recurrence::monthly(d(2026, 1, 1));
            recurrence.multiplier = multiplier;
            b.create_budget(NewBudget {
                name: "Hogar".into(),
                description: String::new(),
                num_periods,
                recurrence,
            })
            .map(|_| ())
        };
        attempt(60, 1)?;
        attempt(1, 250)?;
        for (periods, multiplier) in [(61, 1), (1, 251)] {
            assert!(matches!(
                attempt(periods, multiplier),
                Err(Error::InvalidArgument(_))
            ));
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(count(&f.path, "budgets"), 2);
}

// ---------------------------------------------------------------- lotes

#[test]
fn g9_lots_reject_splits_without_amount() {
    let f = fixture();
    write(&f, |b| {
        let tx = TxBuilder::new(b.currency("USD")?, d(2026, 12, 15))
            .split(leg(postable(b, "ASSET"), n(0, 100), None))?
            .split(leg(postable(b, "RECEIVABLE"), n(0, 100), None))?
            .balance()?;
        let t = b.commit_transaction(tx)?.transaction;
        for s in t.splits() {
            let account = s.account().unwrap();
            let lot = b.create_lot(account, "Lote")?.guid();
            let r = b.add_split_to_lot(lot, s.guid());
            if account.name() == "ASSET" {
                assert!(
                    matches!(&r, Err(Error::FailedPrecondition(m)) if m.contains("zero amount")),
                    "{r:?}"
                );
            } else {
                // En A/R y A/P el visor de lotes sí los muestra.
                assert_eq!(r?.splits().len(), 1);
            }
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn invoice_split_cannot_leave_its_lot() {
    let f = fixture();
    write(&f, |b| {
        let inv = invoice(b, true)?;
        b.add_invoice_entry(inv, entry(b, "INCOME"))?;
        let t = b.post_invoice(inv, posting(b, "RECEIVABLE"))?;
        let receivable = acc(b, "RECEIVABLE");
        let split = t
            .splits()
            .into_iter()
            .find(|s| s.account() == Some(receivable))
            .unwrap();
        let other = b.create_lot(receivable, "Otro")?;
        let e = b.add_split_to_lot(other.guid(), split.guid()).unwrap_err();
        assert!(matches!(e, Error::FailedPrecondition(_)), "{e}");
        assert!(split.lot().is_some_and(|l| l != other));
        assert_eq!(inv.balance_due(), Some(n(5000, 100)));
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------- confirmaciones

#[test]
fn c1_unreconciling_needs_confirmation() {
    let f = fixture();
    write(&f, |b| {
        let t = post(b, "Activos:Banco", "Gastos:Comida", 700)?;
        let split = b.transaction(t)?.splits()[0].guid();
        let set = |state, date, confirm| {
            b.set_reconcile_state(split, state, date, confirm)
                .map(|s| (s.reconcile_state(), s.date_reconciled()))
        };
        // Entre "n" y "c" no se pide nada.
        set(ReconcileState::Cleared, None, false)?;
        set(ReconcileState::New, None, false)?;
        let (first, second) = (d(2026, 12, 18), d(2026, 12, 20));
        set(ReconcileState::Reconciled, Some(first), false)?;
        for state in [
            ReconcileState::New,
            ReconcileState::Cleared,
            ReconcileState::Frozen,
        ] {
            let e = set(state, None, false).unwrap_err();
            assert!(
                matches!(&e, Error::FailedPrecondition(m) if m.contains("confirm_unreconcile")),
                "{state:?}: {e}"
            );
        }
        // Sigue conciliado; corregir la fecha no es desconciliar.
        assert_eq!(b.split(split)?.date_reconciled(), Some(first));
        assert_eq!(
            set(ReconcileState::Reconciled, Some(second), false)?,
            (ReconcileState::Reconciled, Some(second))
        );
        assert_eq!(
            set(ReconcileState::New, None, true)?,
            (ReconcileState::New, None)
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn c2_replacing_a_price_needs_confirmation() {
    let f = fixture();
    let add = |from: &'static str, to: &'static str, day, value, replace_existing| {
        write(&f, move |b| {
            b.add_price(NewPrice {
                commodity: b.currency(from)?.commodity(),
                currency: b.currency(to)?,
                date: d(2026, 12, day),
                value,
                price_type: PriceType::Last,
                replace_existing,
            })
            .map(|p| p.guid)
        })
    };
    let first = add("EUR", "USD", 19, n(108, 100), false).unwrap();
    let e = add("EUR", "USD", 19, n(109, 100), false).unwrap_err();
    assert!(
        matches!(&e, Error::AlreadyExists(m) if m.contains(&first.to_string())),
        "{e}"
    );
    // GnuCash busca el par en ambos sentidos.
    assert!(matches!(
        add("USD", "EUR", 19, n(92, 100), false),
        Err(Error::AlreadyExists(_))
    ));
    // Otro día no es un reemplazo.
    add("EUR", "USD", 20, n(110, 100), false).unwrap();
    assert_eq!(count(&f.path, "prices"), 2);

    let second = add("EUR", "USD", 19, n(109, 100), true).unwrap();
    assert_ne!(first, second);
    assert_eq!(count(&f.path, "prices"), 2, "reemplaza, no agrega");
}
