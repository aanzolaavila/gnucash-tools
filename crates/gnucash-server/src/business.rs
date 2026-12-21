//! `BusinessService`: clientes, proveedores, facturas y pagos.
use gnucash::{
    Book, Customer, Invoice, Mode, NewEntry, NewInvoice, NewParty, NewPayment, Owner, PostInvoice,
    PostableAccount, Vendor, Writable,
};
use tonic::Request;
use tracing::instrument;

use crate::convert::{self, find_account, pb_date, pb_numeric, show_date, show_ref};
use crate::error::at;
use crate::pb;
use crate::services::{Rpc, Services, Summary, inner};

impl Summary for pb::Party {
    fn summary(&self) -> String {
        format!("id={} guid={}", self.id, self.guid)
    }
}

impl Summary for pb::ListPartiesResponse {
    fn summary(&self) -> String {
        format!("parties={}", self.parties.len())
    }
}

impl Summary for pb::Invoice {
    fn summary(&self) -> String {
        format!(
            "id={} guid={} entries={} posted={}",
            self.id,
            self.guid,
            self.entries.len(),
            self.posted
        )
    }
}

impl Summary for pb::ListInvoicesResponse {
    fn summary(&self) -> String {
        format!("invoices={}", self.invoices.len())
    }
}

impl Summary for pb::PaymentResult {
    fn summary(&self) -> String {
        match &self.transaction {
            Some(t) => format!("transaction={}", t.guid),
            None => "no transaction".into(),
        }
    }
}

macro_rules! pb_party {
    ($p:expr) => {{
        let p = $p;
        pb::Party {
            guid: p.guid().to_string(),
            id: p.id(),
            name: p.name(),
            currency: p.currency().map(|c| c.iso_code()).unwrap_or_default(),
            notes: p.notes(),
            email: p.email(),
            active: p.is_active(),
            balance: Some(pb_numeric(p.balance())),
        }
    }};
}

fn pb_customer(c: Customer<'_>) -> pb::Party {
    pb_party!(c)
}
fn pb_vendor(v: Vendor<'_>) -> pb::Party {
    pb_party!(v)
}

fn pb_invoice(i: Invoice<'_>) -> pb::Invoice {
    let owner = i.owner();
    pb::Invoice {
        guid: i.guid().to_string(),
        id: i.id(),
        r#type: i.type_name(),
        owner_guid: owner.map(|o| o.guid().to_string()).unwrap_or_default(),
        owner_name: owner.map(Owner::name).unwrap_or_default(),
        owner_is_customer: owner.is_some_and(Owner::is_customer),
        currency: i.currency().map(|c| c.iso_code()).unwrap_or_default(),
        date_opened: pb_date(i.date_opened()),
        notes: i.notes(),
        entries: i
            .entries()
            .into_iter()
            .map(|e| {
                let acc = e.account();
                pb::InvoiceEntry {
                    guid: e.guid().to_string(),
                    date: pb_date(e.date()),
                    description: e.description(),
                    action: e.action(),
                    quantity: Some(pb_numeric(e.quantity())),
                    price: Some(pb_numeric(e.price())),
                    account_guid: acc.map(|a| a.guid().to_string()).unwrap_or_default(),
                    account_full_name: acc.map(|a| a.full_name()).unwrap_or_default(),
                    value: Some(pb_numeric(e.value())),
                }
            })
            .collect(),
        total: Some(pb_numeric(i.total())),
        posted: i.is_posted(),
        date_posted: pb_date(i.date_posted()),
        date_due: pb_date(i.date_due()),
        posted_account_guid: i
            .posted_account()
            .map(|a| a.guid().to_string())
            .unwrap_or_default(),
        posted_transaction_guid: i
            .posted_transaction()
            .map(|t| t.guid().to_string())
            .unwrap_or_default(),
        balance_due: i.balance_due().map(pb_numeric),
        paid: i.is_paid(),
    }
}

fn new_party<'b>(
    book: &'b Book<'_, Writable>,
    req: pb::CreatePartyRequest,
) -> gnucash::Result<NewParty<'b>> {
    Ok(NewParty {
        id: req.id,
        name: req.name,
        currency: book.currency(&req.currency).map_err(at("currency"))?,
        notes: req.notes,
        email: req.email,
    })
}

fn find_invoice<'b, M: Mode>(
    book: &'b Book<'_, M>,
    guid: &str,
    field: &str,
) -> gnucash::Result<Invoice<'b>> {
    book.invoice(guid.parse().map_err(at(field))?)
        .map_err(at(field))
}

fn postable<'b>(
    book: &'b Book<'_, Writable>,
    r: Option<pb::AccountRef>,
    field: &str,
) -> gnucash::Result<PostableAccount<'b>> {
    PostableAccount::try_from(find_account(book, r, field)?).map_err(at(field))
}

#[tonic::async_trait]
impl pb::business_service_server::BusinessService for Services {
    #[instrument(name = "CreateCustomer", skip_all, fields(id = %req.get_ref().id, currency = %req.get_ref().currency))]
    async fn create_customer(&self, req: Request<pb::CreatePartyRequest>) -> Rpc<pb::Party> {
        let req = inner(req);
        self.call(move |ctx| ctx.write(|b| Ok(pb_customer(b.create_customer(new_party(b, req)?)?))))
            .await
    }

    #[instrument(name = "ListCustomers", skip_all, fields(include_inactive = req.get_ref().include_inactive))]
    async fn list_customers(
        &self,
        req: Request<pb::ListPartiesRequest>,
    ) -> Rpc<pb::ListPartiesResponse> {
        let all = inner(req).include_inactive;
        self.call(move |ctx| {
            ctx.read(|b| {
                let parties = b
                    .customers()
                    .into_iter()
                    .filter(|c| all || c.is_active())
                    .map(pb_customer)
                    .collect();
                Ok(pb::ListPartiesResponse { parties })
            })
        })
        .await
    }

    #[instrument(name = "GetCustomer", skip_all, fields(guid = %req.get_ref().guid))]
    async fn get_customer(&self, req: Request<pb::GetPartyRequest>) -> Rpc<pb::Party> {
        let guid = inner(req).guid;
        self.call(move |ctx| {
            ctx.read(|b| Ok(pb_customer(b.customer(guid.parse().map_err(at("guid"))?)?)))
        })
        .await
    }

    #[instrument(name = "CreateVendor", skip_all, fields(id = %req.get_ref().id, currency = %req.get_ref().currency))]
    async fn create_vendor(&self, req: Request<pb::CreatePartyRequest>) -> Rpc<pb::Party> {
        let req = inner(req);
        self.call(move |ctx| ctx.write(|b| Ok(pb_vendor(b.create_vendor(new_party(b, req)?)?))))
            .await
    }

    #[instrument(name = "ListVendors", skip_all, fields(include_inactive = req.get_ref().include_inactive))]
    async fn list_vendors(
        &self,
        req: Request<pb::ListPartiesRequest>,
    ) -> Rpc<pb::ListPartiesResponse> {
        let all = inner(req).include_inactive;
        self.call(move |ctx| {
            ctx.read(|b| {
                let parties = b
                    .vendors()
                    .into_iter()
                    .filter(|v| all || v.is_active())
                    .map(pb_vendor)
                    .collect();
                Ok(pb::ListPartiesResponse { parties })
            })
        })
        .await
    }

    #[instrument(name = "GetVendor", skip_all, fields(guid = %req.get_ref().guid))]
    async fn get_vendor(&self, req: Request<pb::GetPartyRequest>) -> Rpc<pb::Party> {
        let guid = inner(req).guid;
        self.call(move |ctx| {
            ctx.read(|b| Ok(pb_vendor(b.vendor(guid.parse().map_err(at("guid"))?)?)))
        })
        .await
    }

    #[instrument(name = "CreateInvoice", skip_all, fields(
        id = %req.get_ref().id,
        owner = %req.get_ref().owner_guid,
        date = %show_date(&req.get_ref().date_opened),
    ))]
    async fn create_invoice(&self, req: Request<pb::CreateInvoiceRequest>) -> Rpc<pb::Invoice> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|b| {
                let owner = b
                    .owner(req.owner_guid.parse().map_err(at("owner_guid"))?)
                    .map_err(at("owner_guid"))?;
                let currency = match req.currency.as_str() {
                    "" => None,
                    iso => Some(b.currency(iso).map_err(at("currency"))?),
                };
                let inv = b.create_invoice(NewInvoice {
                    id: req.id,
                    owner,
                    currency,
                    date_opened: convert::date(req.date_opened, "date_opened")?,
                    notes: req.notes,
                })?;
                Ok(pb_invoice(inv))
            })
        })
        .await
    }

    #[instrument(name = "AddInvoiceEntry", skip_all, fields(
        invoice = %req.get_ref().invoice_guid,
        account = %show_ref(&req.get_ref().account),
    ))]
    async fn add_invoice_entry(
        &self,
        req: Request<pb::AddInvoiceEntryRequest>,
    ) -> Rpc<pb::Invoice> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|b| {
                let inv = find_invoice(b, &req.invoice_guid, "invoice_guid")?;
                let date = match req.date {
                    Some(d) => convert::date(Some(d), "date")?,
                    None => inv.date_opened().ok_or_else(|| {
                        gnucash::Error::InvalidArgument("date is required".into())
                    })?,
                };
                b.add_invoice_entry(
                    inv,
                    NewEntry {
                        date,
                        description: req.description,
                        action: req.action,
                        quantity: convert::numeric(req.quantity, "quantity")?,
                        price: convert::numeric(req.price, "price")?,
                        account: postable(b, req.account, "account")?,
                    },
                )?;
                Ok(pb_invoice(inv))
            })
        })
        .await
    }

    #[instrument(name = "PostInvoice", skip_all, fields(
        invoice = %req.get_ref().invoice_guid,
        account = %show_ref(&req.get_ref().account),
        date = %show_date(&req.get_ref().post_date),
    ))]
    async fn post_invoice(&self, req: Request<pb::PostInvoiceRequest>) -> Rpc<pb::Invoice> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|b| {
                let inv = find_invoice(b, &req.invoice_guid, "invoice_guid")?;
                let post_date = convert::date(req.post_date, "post_date")?;
                let due_date = convert::opt_date(req.due_date, "due_date")?.unwrap_or(post_date);
                b.post_invoice(
                    inv,
                    PostInvoice {
                        account: postable(b, req.account, "account")?,
                        post_date,
                        due_date,
                        memo: req.memo,
                        accumulate_splits: req.accumulate_splits,
                    },
                )?;
                Ok(pb_invoice(inv))
            })
        })
        .await
    }

    #[instrument(name = "GetInvoice", skip_all, fields(guid = %req.get_ref().guid))]
    async fn get_invoice(&self, req: Request<pb::GetInvoiceRequest>) -> Rpc<pb::Invoice> {
        let guid = inner(req).guid;
        self.call(move |ctx| ctx.read(|b| Ok(pb_invoice(find_invoice(b, &guid, "guid")?))))
            .await
    }

    #[instrument(name = "ListInvoices", skip_all, fields(owner = %req.get_ref().owner_guid))]
    async fn list_invoices(
        &self,
        req: Request<pb::ListInvoicesRequest>,
    ) -> Rpc<pb::ListInvoicesResponse> {
        let owner = inner(req).owner_guid;
        self.call(move |ctx| {
            ctx.read(|b| {
                let owner = match owner.as_str() {
                    "" => None,
                    g => Some(b.owner(g.parse().map_err(at("owner_guid"))?)?.guid()),
                };
                let invoices = b
                    .invoices()
                    .into_iter()
                    .filter(|i| owner.is_none() || i.owner().map(Owner::guid) == owner)
                    .map(pb_invoice)
                    .collect();
                Ok(pb::ListInvoicesResponse { invoices })
            })
        })
        .await
    }

    #[instrument(name = "ApplyPayment", skip_all, fields(
        owner = %req.get_ref().owner_guid,
        posted_account = %show_ref(&req.get_ref().posted_account),
        transfer_account = %show_ref(&req.get_ref().transfer_account),
        date = %show_date(&req.get_ref().date),
    ))]
    async fn apply_payment(&self, req: Request<pb::ApplyPaymentRequest>) -> Rpc<pb::PaymentResult> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|b| {
                let owner = b
                    .owner(req.owner_guid.parse().map_err(at("owner_guid"))?)
                    .map_err(at("owner_guid"))?;
                let p = b.apply_payment(NewPayment {
                    owner,
                    posted_account: postable(b, req.posted_account, "posted_account")?,
                    transfer_account: postable(b, req.transfer_account, "transfer_account")?,
                    amount: convert::numeric(req.amount, "amount")?,
                    date: convert::date(req.date, "date")?,
                    memo: req.memo,
                    num: req.num,
                })?;
                Ok(pb::PaymentResult {
                    transaction: p.transaction.map(convert::pb_transaction),
                    owner_balance: Some(pb_numeric(p.owner_balance)),
                })
            })
        })
        .await
    }
}
