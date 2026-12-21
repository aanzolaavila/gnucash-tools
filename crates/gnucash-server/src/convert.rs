//! Conversión entre mensajes protobuf y tipos del dominio.
use gnucash::{
    Account, AccountRef, AccountType, Book, Date, Error, Lot, Mode, Numeric, PriceInfo, Result,
    Split, Transaction,
};

use crate::error::at;
use crate::pb;

fn required<T>(v: Option<T>, field: &str) -> Result<T> {
    v.ok_or_else(|| Error::InvalidArgument(format!("{field} is required")))
}

pub fn numeric(n: Option<pb::Numeric>, field: &str) -> Result<Numeric> {
    let n = required(n, field)?;
    Numeric::new(n.num, n.denom).map_err(at(field))
}

pub fn opt_numeric(n: Option<pb::Numeric>, field: &str) -> Result<Option<Numeric>> {
    n.map(|n| Numeric::new(n.num, n.denom).map_err(at(field)))
        .transpose()
}

pub fn date(d: Option<pb::Date>, field: &str) -> Result<Date> {
    let d = required(d, field)?;
    let bad = || Error::InvalidArgument(format!("{field}: invalid date"));
    let (m, day) = (
        u32::try_from(d.month).map_err(|_| bad())?,
        u32::try_from(d.day).map_err(|_| bad())?,
    );
    Date::new(d.year, m, day).map_err(|_| bad())
}

pub fn account_ref(r: Option<pb::AccountRef>, field: &str) -> Result<AccountRef> {
    use pb::account_ref::Ref;
    match r.and_then(|r| r.r#ref) {
        Some(Ref::Guid(g)) => Ok(AccountRef::Guid(g.parse().map_err(at(field))?)),
        Some(Ref::FullName(n)) => Ok(AccountRef::FullName(n)),
        None => Err(Error::InvalidArgument(format!(
            "{field}: guid or full_name is required"
        ))),
    }
}

pub fn find_account<'b, M: Mode>(
    book: &'b Book<'_, M>,
    r: Option<pb::AccountRef>,
    field: &str,
) -> Result<Account<'b>> {
    book.account(&account_ref(r, field)?).map_err(at(field))
}

pub fn account_type(t: i32) -> Result<AccountType> {
    use pb::AccountType as P;
    Ok(match P::try_from(t).unwrap_or(P::Unspecified) {
        P::Bank => AccountType::Bank,
        P::Cash => AccountType::Cash,
        P::Asset => AccountType::Asset,
        P::Credit => AccountType::Credit,
        P::Liability => AccountType::Liability,
        P::Stock => AccountType::Stock,
        P::Mutual => AccountType::Mutual,
        P::Currency => AccountType::Currency,
        P::Income => AccountType::Income,
        P::Expense => AccountType::Expense,
        P::Equity => AccountType::Equity,
        P::Receivable => AccountType::Receivable,
        P::Payable => AccountType::Payable,
        P::Trading => AccountType::Trading,
        P::Root | P::Unspecified => {
            return Err(Error::InvalidArgument(
                "type is required and cannot be ROOT".into(),
            ));
        }
    })
}

fn pb_account_type(t: Option<AccountType>) -> pb::AccountType {
    use pb::AccountType as P;
    match t {
        None => P::Unspecified,
        Some(t) => match t {
            AccountType::Bank => P::Bank,
            AccountType::Cash => P::Cash,
            AccountType::Asset => P::Asset,
            AccountType::Credit => P::Credit,
            AccountType::Liability => P::Liability,
            AccountType::Stock => P::Stock,
            AccountType::Mutual => P::Mutual,
            AccountType::Currency => P::Currency,
            AccountType::Income => P::Income,
            AccountType::Expense => P::Expense,
            AccountType::Equity => P::Equity,
            AccountType::Receivable => P::Receivable,
            AccountType::Payable => P::Payable,
            AccountType::Root => P::Root,
            AccountType::Trading => P::Trading,
        },
    }
}

pub(crate) fn pb_numeric(n: Numeric) -> pb::Numeric {
    pb::Numeric {
        num: n.num(),
        denom: n.denom(),
    }
}

pub(crate) fn pb_date(d: Option<Date>) -> Option<pb::Date> {
    d.map(|d| pb::Date {
        year: d.year(),
        month: d.month() as i32,
        day: d.day() as i32,
    })
}

pub fn pb_account(a: Account<'_>) -> pb::Account {
    pb::Account {
        guid: a.guid().to_string(),
        name: a.name(),
        full_name: a.full_name(),
        r#type: pb_account_type(a.account_type()).into(),
        commodity: a.commodity().map(|c| pb::CommodityRef {
            namespace: c.namespace(),
            mnemonic: c.mnemonic(),
        }),
        parent_guid: a.parent().map(|p| p.guid().to_string()).unwrap_or_default(),
        code: a.code(),
        description: a.description(),
        placeholder: a.is_placeholder(),
        hidden: a.is_hidden(),
        balance: Some(pb_numeric(a.balance())),
        total_balance: Some(pb_numeric(a.total_balance())),
    }
}

pub fn pb_register(r: gnucash::Register<'_>) -> pb::AccountRegister {
    pb::AccountRegister {
        account: Some(pb_account(r.account)),
        opening_balance: Some(pb_numeric(r.opening_balance)),
        closing_balance: Some(pb_numeric(r.closing_balance)),
        entries: r
            .entries
            .into_iter()
            .map(|e| pb::RegisterEntry {
                split_guid: e.split.guid().to_string(),
                transaction_guid: e.transaction.guid().to_string(),
                post_date: pb_date(e.transaction.post_date()),
                num: e.transaction.num(),
                description: e.transaction.description(),
                memo: e.split.memo(),
                action: e.split.action(),
                transfer_account: e.transfer.map(|a| a.full_name()).unwrap_or_default(),
                transfer_account_guid: e.transfer.map(|a| a.guid().to_string()).unwrap_or_default(),
                split_count: i32::try_from(e.split_count).unwrap_or(i32::MAX),
                reconcile_state: e.split.reconcile_state().as_char().to_string(),
                amount: Some(pb_numeric(e.split.amount())),
                value: Some(pb_numeric(e.split.value())),
                balance: Some(pb_numeric(e.balance)),
            })
            .collect(),
    }
}

pub fn opt_date(d: Option<pb::Date>, field: &str) -> Result<Option<Date>> {
    match d {
        Some(d) => date(Some(d), field).map(Some),
        None => Ok(None),
    }
}

pub fn pb_balance(a: Account<'_>, as_of: Option<Date>, include_subaccounts: bool) -> pb::Balance {
    let balance = match as_of {
        Some(d) => a.balance_as_of(d, include_subaccounts),
        None if include_subaccounts => a.total_balance(),
        None => a.balance(),
    };
    pb::Balance {
        account_guid: a.guid().to_string(),
        account_full_name: a.full_name(),
        commodity: a.commodity().map(|c| pb::CommodityRef {
            namespace: c.namespace(),
            mnemonic: c.mnemonic(),
        }),
        as_of: pb_date(as_of),
        include_subaccounts,
        balance: Some(pb_numeric(balance)),
        cleared: Some(pb_numeric(a.cleared_balance(include_subaccounts))),
        reconciled: Some(pb_numeric(a.reconciled_balance(include_subaccounts))),
    }
}

pub fn pb_committed(c: gnucash::Committed<'_>) -> pb::Transaction {
    pb::Transaction {
        replayed: c.replayed,
        ..pb_transaction(c.transaction)
    }
}

pub fn pb_transaction(t: Transaction<'_>) -> pb::Transaction {
    pb::Transaction {
        idempotency_key: t.idempotency_key().unwrap_or_default(),
        replayed: false,
        guid: t.guid().to_string(),
        post_date: pb_date(t.post_date()),
        currency: t.currency().map(|c| c.iso_code()).unwrap_or_default(),
        num: t.num(),
        description: t.description(),
        notes: t.notes(),
        splits: t.splits().into_iter().map(pb_split).collect(),
    }
}

pub fn pb_split(s: Split<'_>) -> pb::Split {
    let acc = s.account();
    pb::Split {
        guid: s.guid().to_string(),
        account_guid: acc.map(|a| a.guid().to_string()).unwrap_or_default(),
        account_full_name: acc.map(|a| a.full_name()).unwrap_or_default(),
        value: Some(pb_numeric(s.value())),
        amount: Some(pb_numeric(s.amount())),
        memo: s.memo(),
        action: s.action(),
        reconcile_state: s.reconcile_state().as_char().to_string(),
    }
}

pub fn pb_lot(l: Lot<'_>) -> pb::Lot {
    pb::Lot {
        guid: l.guid().to_string(),
        account_guid: l
            .account()
            .map(|a| a.guid().to_string())
            .unwrap_or_default(),
        title: l.title(),
        balance: Some(pb_numeric(l.balance())),
        is_closed: l.is_closed(),
        split_guids: l
            .splits()
            .into_iter()
            .map(|s| s.guid().to_string())
            .collect(),
    }
}

pub fn pb_price(p: PriceInfo) -> pb::Price {
    pb::Price {
        guid: p.guid.to_string(),
        commodity: Some(pb::CommodityRef {
            namespace: p.commodity_namespace,
            mnemonic: p.commodity_mnemonic,
        }),
        currency: p.currency,
        date: pb_date(p.date),
        value: Some(pb_numeric(p.value)),
        source: p.source,
        r#type: p.price_type,
    }
}

// ---------------------------------------------------------------- para logs

pub fn show_ref(r: &Option<pb::AccountRef>) -> String {
    match r.as_ref().and_then(|r| r.r#ref.as_ref()) {
        Some(pb::account_ref::Ref::Guid(g)) => g.clone(),
        Some(pb::account_ref::Ref::FullName(n)) => n.clone(),
        None => "-".into(),
    }
}

pub fn show_commodity(c: &Option<pb::CommodityRef>) -> String {
    match c {
        Some(c) if c.namespace == "CURRENCY" => c.mnemonic.clone(),
        Some(c) => format!("{}:{}", c.namespace, c.mnemonic),
        None => "-".into(),
    }
}

pub fn show_date(d: &Option<pb::Date>) -> String {
    match d {
        Some(d) => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
        None => "-".into(),
    }
}

pub fn pb_event(e: &gnucash::EngineEvent) -> pb::Event {
    use gnucash::EventKind;
    let r#type = match e.kind {
        EventKind::Create => pb::EventType::Create,
        EventKind::Modify => pb::EventType::Modify,
        EventKind::Destroy => pb::EventType::Destroy,
        EventKind::Add => pb::EventType::Add,
        EventKind::Remove => pb::EventType::Remove,
    };
    pb::Event {
        entity_type: e.entity_type.clone(),
        guid: e.guid.to_string(),
        r#type: r#type.into(),
    }
}
