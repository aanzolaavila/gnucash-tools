//! Tests del módulo de negocios: clientes, proveedores, facturas y pagos.
mod common;

use common::*;
use gnucash::*;

/// `seed` + Activos:CxC (A/R), Pasivos:CxP (A/P) e Ingresos:Ventas.
fn seed_business(engine: &Engine) {
    seed(engine);
    engine
        .run(|ctx| {
            ctx.write(|book| {
                let usd = book.currency("USD")?.commodity();
                let mk = |name: &str, t, parent| NewAccount {
                    name: name.into(),
                    account_type: t,
                    commodity: usd,
                    parent,
                    code: String::new(),
                    description: String::new(),
                    placeholder: false,
                };
                let activos = book.account(&AccountRef::FullName("Activos".into()))?;
                book.create_account(mk("CxC", AccountType::Receivable, Some(activos)))?;
                book.create_account(mk("Pasivos", AccountType::Liability, None))?;
                let pasivos = book.account(&AccountRef::FullName("Pasivos".into()))?;
                book.create_account(mk("CxP", AccountType::Payable, Some(pasivos)))?;
                book.create_account(mk("Ingresos", AccountType::Income, None))?;
                let ing = book.account(&AccountRef::FullName("Ingresos".into()))?;
                book.create_account(mk("Ventas", AccountType::Income, Some(ing)))?;
                Ok(())
            })
        })
        .unwrap();
}

fn acc<'b>(book: &'b Book<'_, Writable>, name: &str) -> Result<PostableAccount<'b>> {
    book.account(&AccountRef::FullName(name.into()))
        .and_then(PostableAccount::try_from)
}

fn party<'b>(book: &'b Book<'_, Writable>, id: &str, name: &str) -> Result<NewParty<'b>> {
    Ok(NewParty {
        id: id.into(),
        name: name.into(),
        currency: book.currency("USD")?,
        notes: String::new(),
        email: "pagos@example.com".into(),
    })
}

fn d(day: u32) -> Date {
    Date::new(2026, 12, day).unwrap()
}

#[test]
fn customers_and_vendors_are_created_listed_and_found() {
    let f = start(SessionMode::Persistent, true);
    seed_business(&f.engine);
    let (cg, vg) = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let c = b.create_customer(party(b, "", "ACME")?)?;
                let v = b.create_vendor(party(b, "P-1", "Papelería")?)?;
                assert!(!c.id().is_empty(), "sin id se asigna el siguiente número");
                assert_eq!(v.id(), "P-1");
                assert_eq!(c.email(), "pagos@example.com");
                let dup = b.create_vendor(party(b, "P-1", "Otro")?).unwrap_err();
                assert!(matches!(dup, Error::AlreadyExists(_)), "{dup:?}");
                assert!(matches!(
                    b.create_customer(party(b, "", " ")?).unwrap_err(),
                    Error::InvalidArgument(_)
                ));
                Ok((c.guid(), v.guid()))
            })
        })
        .unwrap();
    assert_eq!(count(&f.path, "customers"), 1);
    assert_eq!(count(&f.path, "vendors"), 1);
    f.engine
        .run(move |ctx| {
            ctx.read(|b| {
                assert_eq!(b.customers().len(), 1);
                assert_eq!(b.vendors().len(), 1);
                assert_eq!(b.customer(cg)?.name(), "ACME");
                assert_eq!(b.vendor(vg)?.currency().unwrap().iso_code(), "USD");
                assert!(b.owner(vg)?.posting_account_type() == AccountType::Payable);
                assert!(matches!(b.customer(vg), Err(Error::NotFound(_))));
                Ok(())
            })
        })
        .unwrap();
}

#[test]
fn invoice_is_posted_and_paid() {
    let f = start(SessionMode::Persistent, true);
    seed_business(&f.engine);
    let engine = std::sync::Arc::new(f.engine);
    let events = engine.clone();
    engine
        .run(move |ctx| {
            ctx.write(|b| {
                let c = b.create_customer(party(b, "C-1", "ACME")?)?;
                let inv = b.create_invoice(NewInvoice {
                    id: String::new(),
                    owner: c.into(),
                    currency: None,
                    date_opened: d(1),
                    notes: "diciembre".into(),
                })?;
                // Postear sin líneas no tiene sentido.
                let post = || PostInvoice {
                    account: acc(b, "Activos:CxC").unwrap(),
                    post_date: d(2),
                    due_date: d(30),
                    memo: "factura".into(),
                    accumulate_splits: true,
                };
                assert!(matches!(
                    b.post_invoice(inv, post()),
                    Err(Error::FailedPrecondition(_))
                ));
                for (q, price) in [(n(2, 1), n(5000, 100)), (n(1, 1), n(2550, 100))] {
                    b.add_invoice_entry(
                        inv,
                        NewEntry {
                            date: d(1),
                            description: "servicio".into(),
                            action: "Hours".into(),
                            quantity: q,
                            price,
                            account: acc(b, "Ingresos:Ventas")?,
                        },
                    )?;
                }
                // Cuenta de gasto en una factura de cliente: rechazada.
                let bad = b.add_invoice_entry(
                    inv,
                    NewEntry {
                        date: d(1),
                        description: "x".into(),
                        action: String::new(),
                        quantity: n(1, 1),
                        price: n(1, 1),
                        account: acc(b, "Gastos:Comida")?,
                    },
                );
                assert!(matches!(bad, Err(Error::InvalidArgument(_))));
                assert_eq!(inv.entries().len(), 2);
                assert_eq!(inv.total(), n(12550, 100));

                // A/P en una factura de cliente: rechazada.
                let mut wrong = post();
                wrong.account = acc(b, "Pasivos:CxP")?;
                assert!(matches!(
                    b.post_invoice(inv, wrong),
                    Err(Error::InvalidArgument(_))
                ));

                let mut rx = events.subscribe();
                let tx = b.post_invoice(inv, post())?;
                // El motor crea por dentro un libro auxiliar con todas sus
                // monedas: esos eventos no se publican.
                let mut seen = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(e) => seen.push(e),
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                        Err(e) => panic!("{e}"), // Lagged: demasiados eventos
                    }
                }
                assert!(
                    seen.iter()
                        .all(|e| e.entity_type != "Commodity" && e.entity_type != "Book"),
                    "{seen:?}"
                );
                assert!(seen.iter().any(|e| e.guid == inv.guid()), "{seen:?}");
                assert!(inv.is_posted() && !inv.is_paid());
                assert_eq!(inv.date_due(), Some(d(30)));
                assert_eq!(inv.balance_due(), Some(n(12550, 100)));
                assert_eq!(inv.posted_transaction().map(|t| t.guid()), Some(tx.guid()));
                assert_eq!(c.balance(), n(12550, 100));
                assert!(matches!(
                    b.post_invoice(inv, post()),
                    Err(Error::FailedPrecondition(_))
                ));

                // Pago parcial y luego el resto.
                let pay = |cents| NewPayment {
                    owner: c.into(),
                    posted_account: acc(b, "Activos:CxC").unwrap(),
                    transfer_account: acc(b, "Activos:Banco").unwrap(),
                    amount: n(cents, 100),
                    date: d(10),
                    memo: "abono".into(),
                    num: "TRF-1".into(),
                };
                let p = b.apply_payment(pay(5000))?;
                assert!(p.transaction.is_some());
                assert_eq!(p.owner_balance, n(7550, 100));
                assert_eq!(inv.balance_due(), Some(n(7550, 100)));
                assert!(!inv.is_paid());
                b.apply_payment(pay(7550))?;
                assert!(inv.is_paid());
                assert!(c.balance().is_zero());
                let bank = b.account(&AccountRef::FullName("Activos:Banco".into()))?;
                assert_eq!(bank.balance(), n(12550, 100));
                // Más decimales que la moneda: se rechaza, no se redondea.
                let mut sub_cent = pay(0);
                sub_cent.amount = n(10005, 1000);
                let e = b.apply_payment(sub_cent).unwrap_err();
                assert!(
                    matches!(&e, Error::InvalidArgument(m) if m.starts_with("amount: ")),
                    "{e}"
                );
                assert_eq!(bank.balance(), n(12550, 100));
                // Otro denominador pero exacto en centavos: se acepta.
                let mut exact = pay(0);
                exact.amount = n(10050, 1000);
                b.apply_payment(exact)?;
                assert_eq!(bank.balance(), n(13555, 100));
                assert!(matches!(
                    b.apply_payment(pay(0)),
                    Err(Error::InvalidArgument(_))
                ));
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(count(&f.path, "invoices"), 1);
    assert_eq!(count(&f.path, "entries"), 2);
}

#[test]
fn vendor_bill_posts_to_payable() {
    let f = start(SessionMode::Persistent, true);
    seed_business(&f.engine);
    let guid = f
        .engine
        .run(|ctx| {
            ctx.write(|b| {
                let v = b.create_vendor(party(b, "", "Papelería")?)?;
                let bill = b.create_invoice(NewInvoice {
                    id: "B-7".into(),
                    owner: v.into(),
                    currency: None,
                    date_opened: d(3),
                    notes: String::new(),
                })?;
                b.add_invoice_entry(
                    bill,
                    NewEntry {
                        date: d(3),
                        description: "resmas".into(),
                        action: String::new(),
                        quantity: n(3, 1),
                        price: n(1000, 100),
                        account: acc(b, "Gastos:Comida")?,
                    },
                )?;
                b.post_invoice(
                    bill,
                    PostInvoice {
                        account: acc(b, "Pasivos:CxP")?,
                        post_date: d(3),
                        due_date: d(3),
                        memo: String::new(),
                        accumulate_splits: false,
                    },
                )?;
                assert_eq!(bill.type_name(), "Bill");
                assert_eq!(v.balance(), n(3000, 100));
                Ok(bill.guid())
            })
        })
        .unwrap();
    f.engine
        .run(move |ctx| {
            ctx.read(|b| {
                let bill = b.invoice(guid)?;
                assert_eq!(bill.id(), "B-7");
                assert!(bill.is_posted());
                assert!(matches!(bill.owner(), Some(Owner::Vendor(_))));
                assert_eq!(b.invoices().len(), 1);
                Ok(())
            })
        })
        .unwrap();
}
