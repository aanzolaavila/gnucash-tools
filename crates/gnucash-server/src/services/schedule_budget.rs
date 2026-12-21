//! `ScheduledService` y `BudgetService`: transacciones programadas y
//! presupuestos. Submódulo de `services` para reusar `call`, `inner` y `Summary`.
use gnucash::{
    Budget, Date, Error, NewBudget, NewScheduledTransaction, Numeric, ScheduledTransaction,
    TemplateSplit,
};
use tonic::Request;
use tracing::instrument;

use super::{Rpc, Services, Summary, inner};
use crate::convert::{self, find_account, show_date, show_ref};
use crate::error::at;
use crate::pb;

const MAX_OCCURRENCES: i32 = 1000;

fn pb_numeric(n: Numeric) -> pb::Numeric {
    pb::Numeric {
        num: n.num(),
        denom: n.denom(),
    }
}

fn pb_date(d: Date) -> pb::Date {
    pb::Date {
        year: d.year(),
        month: d.month() as i32,
        day: d.day() as i32,
    }
}

fn recurrence(r: Option<pb::Recurrence>, field: &str) -> gnucash::Result<gnucash::Recurrence> {
    use gnucash::{PeriodType as T, WeekendAdjust as W};
    use pb::PeriodType as P;
    let r = r.ok_or_else(|| Error::InvalidArgument(format!("{field} is required")))?;
    let period = match P::try_from(r.period).unwrap_or(P::Unspecified) {
        P::Once => T::Once,
        P::Day => T::Day,
        P::Week => T::Week,
        P::Unspecified | P::Month => T::Month,
        P::EndOfMonth => T::EndOfMonth,
        P::NthWeekday => T::NthWeekday,
        P::LastWeekday => T::LastWeekday,
        P::Year => T::Year,
    };
    let weekend_adjust = match pb::WeekendAdjust::try_from(r.weekend_adjust) {
        Ok(pb::WeekendAdjust::Back) => W::Back,
        Ok(pb::WeekendAdjust::Forward) => W::Forward,
        _ => W::None,
    };
    let multiplier = match r.multiplier {
        0 => 1,
        m => u16::try_from(m).map_err(|_| {
            Error::InvalidArgument(format!("{field}.multiplier must be in 1..=65535"))
        })?,
    };
    Ok(gnucash::Recurrence {
        period,
        multiplier,
        start: convert::date(r.start, &format!("{field}.start"))?,
        weekend_adjust,
    })
}

fn pb_recurrence(r: gnucash::Recurrence) -> pb::Recurrence {
    use gnucash::{PeriodType as T, WeekendAdjust as W};
    use pb::PeriodType as P;
    pb::Recurrence {
        period: match r.period {
            T::Once => P::Once,
            T::Day => P::Day,
            T::Week => P::Week,
            T::Month => P::Month,
            T::EndOfMonth => P::EndOfMonth,
            T::NthWeekday => P::NthWeekday,
            T::LastWeekday => P::LastWeekday,
            T::Year => P::Year,
        }
        .into(),
        multiplier: r.multiplier.into(),
        start: Some(pb_date(r.start)),
        weekend_adjust: match r.weekend_adjust {
            W::None => pb::WeekendAdjust::None,
            W::Back => pb::WeekendAdjust::Back,
            W::Forward => pb::WeekendAdjust::Forward,
        }
        .into(),
    }
}

fn count_i32(n: Option<u32>) -> i32 {
    n.map_or(0, |n| i32::try_from(n).unwrap_or(i32::MAX))
}

fn pb_sx(s: ScheduledTransaction<'_>) -> pb::ScheduledTransaction {
    pb::ScheduledTransaction {
        guid: s.guid().to_string(),
        name: s.name(),
        enabled: s.is_enabled(),
        auto_create: s.auto_create(),
        start_date: s.start_date().map(pb_date),
        end_date: s.end_date().map(pb_date),
        last_occurrence: s.last_occurrence().map(pb_date),
        total_occurrences: count_i32(s.total_occurrences()),
        remaining_occurrences: count_i32(s.remaining_occurrences()),
        schedule: s.schedule().into_iter().map(pb_recurrence).collect(),
        splits: s
            .template_splits()
            .into_iter()
            .map(|t| pb::ScheduledTemplateSplit {
                account_guid: t.account.map(|a| a.guid().to_string()).unwrap_or_default(),
                account_full_name: t.account.map(|a| a.full_name()).unwrap_or_default(),
                amount: Some(pb_numeric(t.amount)),
                memo: t.memo,
            })
            .collect(),
    }
}

fn pb_budget(b: Budget<'_>) -> pb::Budget {
    pb::Budget {
        guid: b.guid().to_string(),
        name: b.name(),
        description: b.description(),
        num_periods: i32::try_from(b.num_periods()).unwrap_or(i32::MAX),
        recurrence: b.recurrence().map(pb_recurrence),
    }
}

fn period(p: i32) -> gnucash::Result<u32> {
    u32::try_from(p).map_err(|_| Error::InvalidArgument("period must be >= 0".into()))
}

fn pb_amount(
    budget: Budget<'_>,
    account: gnucash::Account<'_>,
    period: u32,
) -> gnucash::Result<pb::BudgetAmount> {
    let (start, end) = budget.period_dates(period)?;
    let amount = budget.amount(account, period)?;
    Ok(pb::BudgetAmount {
        budget_guid: budget.guid().to_string(),
        account_guid: account.guid().to_string(),
        account_full_name: account.full_name(),
        period: i32::try_from(period).unwrap_or(i32::MAX),
        period_start: Some(pb_date(start)),
        period_end: Some(pb_date(end)),
        is_set: amount.is_some(),
        amount: amount.map(pb_numeric),
        actual: Some(pb_numeric(budget.actual(account, period)?)),
    })
}

impl Summary for pb::ScheduledTransaction {
    fn summary(&self) -> String {
        format!("guid={} name={}", self.guid, self.name)
    }
}

impl Summary for pb::ListScheduledTransactionsResponse {
    fn summary(&self) -> String {
        format!(
            "scheduled_transactions={}",
            self.scheduled_transactions.len()
        )
    }
}

impl Summary for pb::GetNextOccurrencesResponse {
    fn summary(&self) -> String {
        format!("dates={}", self.dates.len())
    }
}

impl Summary for pb::Budget {
    fn summary(&self) -> String {
        format!("guid={} periods={}", self.guid, self.num_periods)
    }
}

impl Summary for pb::ListBudgetsResponse {
    fn summary(&self) -> String {
        format!("budgets={}", self.budgets.len())
    }
}

impl Summary for pb::BudgetAmount {
    fn summary(&self) -> String {
        format!(
            "budget={} account={} period={} set={}",
            self.budget_guid, self.account_full_name, self.period, self.is_set
        )
    }
}

#[tonic::async_trait]
impl pb::scheduled_service_server::ScheduledService for Services {
    #[instrument(name = "ListScheduledTransactions", skip_all)]
    async fn list_scheduled_transactions(
        &self,
        req: Request<pb::ListScheduledTransactionsRequest>,
    ) -> Rpc<pb::ListScheduledTransactionsResponse> {
        inner(req);
        self.call(|ctx| {
            ctx.read(|book| {
                Ok(pb::ListScheduledTransactionsResponse {
                    scheduled_transactions: book
                        .scheduled_transactions()
                        .into_iter()
                        .map(pb_sx)
                        .collect(),
                })
            })
        })
        .await
    }

    #[instrument(name = "CreateScheduledTransaction", skip_all, fields(
        name = %req.get_ref().name,
        start = %show_date(&req.get_ref().start_date),
        currency = %req.get_ref().currency,
        splits = req.get_ref().splits.len(),
    ))]
    async fn create_scheduled_transaction(
        &self,
        req: Request<pb::CreateScheduledTransactionRequest>,
    ) -> Rpc<pb::ScheduledTransaction> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let occurrences =
                    match req.occurrences {
                        0 => None,
                        n => Some(u32::try_from(n).map_err(|_| {
                            Error::InvalidArgument("occurrences must be >= 0".into())
                        })?),
                    };
                let splits = req
                    .splits
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let f = format!("splits[{i}]");
                        Ok(TemplateSplit {
                            account: find_account(book, s.account, &format!("{f}.account"))?,
                            amount: convert::numeric(s.amount, &format!("{f}.amount"))?,
                        })
                    })
                    .collect::<gnucash::Result<Vec<_>>>()?;
                let sx = book.create_scheduled_transaction(NewScheduledTransaction {
                    name: req.name,
                    recurrence: recurrence(req.recurrence, "recurrence")?,
                    start: convert::opt_date(req.start_date, "start_date")?,
                    end: convert::opt_date(req.end_date, "end_date")?,
                    occurrences,
                    enabled: !req.disabled,
                    auto_create: req.auto_create,
                    currency: book.currency(&req.currency).map_err(at("currency"))?,
                    description: req.description,
                    splits,
                })?;
                Ok(pb_sx(sx))
            })
        })
        .await
    }

    #[instrument(name = "GetNextOccurrences", skip_all, fields(
        guid = %req.get_ref().guid,
        count = req.get_ref().count,
    ))]
    async fn get_next_occurrences(
        &self,
        req: Request<pb::GetNextOccurrencesRequest>,
    ) -> Rpc<pb::GetNextOccurrencesResponse> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                let n = match req.count {
                    0 => 10,
                    n if (1..=MAX_OCCURRENCES).contains(&n) => n as usize,
                    _ => {
                        return Err(Error::InvalidArgument(format!(
                            "count must be in 1..={MAX_OCCURRENCES}"
                        )));
                    }
                };
                let sx = book.scheduled_transaction(req.guid.parse().map_err(at("guid"))?)?;
                Ok(pb::GetNextOccurrencesResponse {
                    dates: sx.next_occurrences(n).into_iter().map(pb_date).collect(),
                })
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl pb::budget_service_server::BudgetService for Services {
    #[instrument(name = "ListBudgets", skip_all)]
    async fn list_budgets(
        &self,
        req: Request<pb::ListBudgetsRequest>,
    ) -> Rpc<pb::ListBudgetsResponse> {
        inner(req);
        self.call(|ctx| {
            ctx.read(|book| {
                Ok(pb::ListBudgetsResponse {
                    budgets: book.budgets().into_iter().map(pb_budget).collect(),
                })
            })
        })
        .await
    }

    #[instrument(name = "CreateBudget", skip_all, fields(
        name = %req.get_ref().name,
        num_periods = req.get_ref().num_periods,
    ))]
    async fn create_budget(&self, req: Request<pb::CreateBudgetRequest>) -> Rpc<pb::Budget> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let num_periods = u32::try_from(req.num_periods)
                    .map_err(|_| Error::InvalidArgument("num_periods must be >= 1".into()))?;
                let b = book.create_budget(NewBudget {
                    name: req.name,
                    description: req.description,
                    num_periods,
                    recurrence: recurrence(req.recurrence, "recurrence")?,
                })?;
                Ok(pb_budget(b))
            })
        })
        .await
    }

    #[instrument(name = "SetBudgetAmount", skip_all, fields(
        budget = %req.get_ref().budget_guid,
        account = %show_ref(&req.get_ref().account),
        period = req.get_ref().period,
        unset = req.get_ref().amount.is_none(),
    ))]
    async fn set_budget_amount(
        &self,
        req: Request<pb::SetBudgetAmountRequest>,
    ) -> Rpc<pb::BudgetAmount> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let budget = book.budget(req.budget_guid.parse().map_err(at("budget_guid"))?)?;
                let account = find_account(book, req.account, "account")?;
                let p = period(req.period)?;
                let amount = convert::opt_numeric(req.amount, "amount")?;
                book.set_budget_amount(budget, account, p, amount)?;
                pb_amount(budget, account, p)
            })
        })
        .await
    }

    #[instrument(name = "GetBudgetAmount", skip_all, fields(
        budget = %req.get_ref().budget_guid,
        account = %show_ref(&req.get_ref().account),
        period = req.get_ref().period,
    ))]
    async fn get_budget_amount(
        &self,
        req: Request<pb::GetBudgetAmountRequest>,
    ) -> Rpc<pb::BudgetAmount> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                let budget = book.budget(req.budget_guid.parse().map_err(at("budget_guid"))?)?;
                let account = find_account(book, req.account, "account")?;
                pb_amount(budget, account, period(req.period)?)
            })
        })
        .await
    }
}
