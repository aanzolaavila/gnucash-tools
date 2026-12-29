//! Implementación de los servicios gRPC. Cada RPC es un closure que corre
//! completo en el hilo del motor; aquí no hay ni una línea de `unsafe`.
//!
//! Logs: cada RPC abre un span con los identificadores de la petición (nunca
//! importes ni memos) y termina con una línea `info` (`ok` + resumen) o
//! `warn`/`error` (código gRPC + mensaje). Con `--debug` se registran además
//! la petición y la respuesta completas.
use std::collections::HashSet;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Instant;

use gnucash::{
    Balanced, Book, Engine, NewAccount, NewPrice, PostableAccount, SessionMode, SplitInput,
    TxBuilder, Writable,
};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Code, Request, Response, Status};
use tracing::{Instrument, instrument};
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::convert::{self, find_account, show_commodity, show_date, show_ref};
use crate::error::{at, to_status};
use crate::pb;

mod schedule_budget;

pub(crate) type Rpc<T> = Result<Response<T>, Status>;

#[derive(Debug, Clone)]
pub struct Services {
    engine: Arc<Engine>,
    /// Pasa a `true` al apagar: cierra los streams para que el apagado
    /// ordenado de tonic no espere a clientes que nunca se van.
    shutdown: watch::Receiver<bool>,
}

impl Services {
    pub fn new(engine: Arc<Engine>, shutdown: watch::Receiver<bool>) -> Self {
        Self { engine, shutdown }
    }

    /// Corre `f` en el hilo del motor y registra el resultado de la RPC.
    pub(crate) async fn call<T: Summary + Debug + Send + 'static>(
        &self,
        f: impl FnOnce(&mut gnucash::EngineCtx) -> gnucash::Result<T> + Send + 'static,
    ) -> Rpc<T> {
        let start = Instant::now();
        let result = self.engine.run_async(f).await;
        let elapsed = start.elapsed();
        let span = tracing::Span::current();
        match result {
            Ok(v) => {
                span.set_attribute("rpc.grpc.status_code", Code::Ok as i64);
                tracing::debug!(response = ?v, "response");
                tracing::info!(?elapsed, result = %v.summary(), "ok");
                Ok(Response::new(v))
            }
            Err(e) => {
                let status = to_status(e);
                let (code, message) = (status.code(), status.message());
                span.set_attribute("rpc.grpc.status_code", code as i64);
                match code {
                    // Rechazos de la petición: el motor hizo su trabajo.
                    Code::InvalidArgument
                    | Code::NotFound
                    | Code::AlreadyExists
                    | Code::FailedPrecondition => {
                        tracing::warn!(?elapsed, ?code, error = message, "rejected");
                    }
                    // Convenciones semánticas de gRPC: en el servidor solo
                    // los fallos propios marcan el span como error.
                    _ => {
                        span.set_status(opentelemetry::trace::Status::error(message.to_owned()));
                        tracing::error!(?elapsed, ?code, error = message, "failed");
                    }
                }
                Err(status)
            }
        }
    }
}

/// Valida una petición de transacción contra el libro y la deja cuadrada.
fn build_transaction<'b>(
    book: &'b Book<'_, Writable>,
    req: pb::CreateTransactionRequest,
) -> gnucash::Result<TxBuilder<'b, Balanced>> {
    let currency = book.currency(&req.currency).map_err(at("currency"))?;
    let post_date = convert::date(req.post_date, "post_date")?;
    let mut tx = TxBuilder::new(currency, post_date)
        .num(req.num)
        .description(req.description)
        .notes(req.notes)
        .idempotency_key(req.idempotency_key);
    for (i, s) in req.splits.into_iter().enumerate() {
        let f = format!("splits[{i}]");
        let account = find_account(book, s.account, &format!("{f}.account"))?;
        let account = PostableAccount::try_from(account).map_err(at(&f))?;
        tx = tx.split(SplitInput {
            account,
            value: convert::numeric(s.value, &format!("{f}.value"))?,
            amount: convert::opt_numeric(s.amount, &format!("{f}.amount"))?,
            memo: s.memo,
            action: s.action,
        })?;
    }
    tx.balance()
}

/// Registra la petición completa (solo en debug) y la desenvuelve.
pub(crate) fn inner<T: Debug>(req: Request<T>) -> T {
    tracing::debug!(peer = ?req.remote_addr(), request = ?req.get_ref(), "request");
    req.into_inner()
}

/// Resumen de una respuesta para la línea `info` de cada RPC.
pub(crate) trait Summary {
    fn summary(&self) -> String;
}

impl Summary for (String, usize) {
    fn summary(&self) -> String {
        format!("root={} accounts={}", self.0, self.1)
    }
}

impl Summary for pb::ListAccountsResponse {
    fn summary(&self) -> String {
        format!("accounts={}", self.accounts.len())
    }
}

impl Summary for pb::Account {
    fn summary(&self) -> String {
        format!("account={} guid={}", self.full_name, self.guid)
    }
}

impl Summary for pb::AccountRegister {
    fn summary(&self) -> String {
        format!("entries={}", self.entries.len())
    }
}

impl Summary for pb::Balance {
    fn summary(&self) -> String {
        format!("account={}", self.account_full_name)
    }
}

impl Summary for pb::Transaction {
    fn summary(&self) -> String {
        let replayed = if self.replayed { " replayed" } else { "" };
        format!("guid={} splits={}{replayed}", self.guid, self.splits.len())
    }
}

impl Summary for pb::BatchCreateTransactionsResponse {
    fn summary(&self) -> String {
        let replayed = self.transactions.iter().filter(|t| t.replayed).count();
        format!(
            "created={} replayed={replayed}",
            self.transactions.len() - replayed
        )
    }
}

impl Summary for pb::DeleteTransactionResponse {
    fn summary(&self) -> String {
        "deleted".into()
    }
}

impl Summary for pb::Split {
    fn summary(&self) -> String {
        format!("split={} state={}", self.guid, self.reconcile_state)
    }
}

impl Summary for pb::Lot {
    fn summary(&self) -> String {
        format!(
            "lot={} splits={} closed={}",
            self.guid,
            self.split_guids.len(),
            self.is_closed
        )
    }
}

impl Summary for pb::ListLotsResponse {
    fn summary(&self) -> String {
        format!("lots={}", self.lots.len())
    }
}

impl Summary for pb::Price {
    fn summary(&self) -> String {
        format!("guid={}", self.guid)
    }
}

#[tonic::async_trait]
impl pb::book_service_server::BookService for Services {
    #[instrument(name = "GetBookInfo", skip_all)]
    async fn get_book_info(&self, req: Request<pb::GetBookInfoRequest>) -> Rpc<pb::BookInfo> {
        inner(req);
        let cfg = self.engine.config();
        let mut info = pb::BookInfo {
            uri: cfg.public_uri(),
            gnucash_version: self.engine.gnucash_version().to_owned(),
            session_mode: match cfg.mode {
                SessionMode::Persistent => "persistent",
                SessionMode::PerRequest => "per-request",
            }
            .into(),
            read_only: cfg.read_only,
            ..Default::default()
        };
        let (root, count) = self
            .call(|ctx| ctx.read(|b| Ok((b.root_account().guid().to_string(), b.accounts().len()))))
            .await?
            .into_inner();
        info.root_account_guid = root;
        info.account_count = i32::try_from(count).unwrap_or(i32::MAX);
        Ok(Response::new(info))
    }
}

#[tonic::async_trait]
impl pb::account_service_server::AccountService for Services {
    #[instrument(name = "ListAccounts", skip_all, fields(include_hidden = req.get_ref().include_hidden))]
    async fn list_accounts(
        &self,
        req: Request<pb::ListAccountsRequest>,
    ) -> Rpc<pb::ListAccountsResponse> {
        let include_hidden = inner(req).include_hidden;
        self.call(move |ctx| {
            ctx.read(|book| {
                let accounts = book
                    .accounts()
                    .into_iter()
                    .filter(|a| include_hidden || !a.is_hidden())
                    .map(convert::pb_account)
                    .collect();
                Ok(pb::ListAccountsResponse { accounts })
            })
        })
        .await
    }

    #[instrument(name = "GetAccount", skip_all, fields(account = %show_ref(&req.get_ref().account)))]
    async fn get_account(&self, req: Request<pb::GetAccountRequest>) -> Rpc<pb::Account> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                Ok(convert::pb_account(find_account(
                    book,
                    req.account,
                    "account",
                )?))
            })
        })
        .await
    }

    #[instrument(name = "GetAccountRegister", skip_all, fields(
        account = %show_ref(&req.get_ref().account),
        from = %show_date(&req.get_ref().from_date),
        to = %show_date(&req.get_ref().to_date),
    ))]
    async fn get_account_register(
        &self,
        req: Request<pb::GetAccountRegisterRequest>,
    ) -> Rpc<pb::AccountRegister> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                let from = convert::opt_date(req.from_date, "from_date")?;
                let to = convert::opt_date(req.to_date, "to_date")?;
                let account = find_account(book, req.account, "account")?;
                Ok(convert::pb_register(account.register(from, to)?))
            })
        })
        .await
    }

    #[instrument(name = "GetBalance", skip_all, fields(
        account = %show_ref(&req.get_ref().account),
        as_of = %show_date(&req.get_ref().as_of),
        include_subaccounts = req.get_ref().include_subaccounts,
    ))]
    async fn get_balance(&self, req: Request<pb::GetBalanceRequest>) -> Rpc<pb::Balance> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                let as_of = convert::opt_date(req.as_of, "as_of")?;
                let account = find_account(book, req.account, "account")?;
                Ok(convert::pb_balance(account, as_of, req.include_subaccounts))
            })
        })
        .await
    }

    #[instrument(name = "CreateAccount", skip_all, fields(
        name = %req.get_ref().name,
        r#type = ?req.get_ref().r#type(),
        commodity = %show_commodity(&req.get_ref().commodity),
        parent = %show_ref(&req.get_ref().parent),
    ))]
    async fn create_account(&self, req: Request<pb::CreateAccountRequest>) -> Rpc<pb::Account> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let account_type = convert::account_type(req.r#type)?;
                let c = req.commodity.unwrap_or_default();
                let commodity = book
                    .commodity(&c.namespace, &c.mnemonic)
                    .map_err(at("commodity"))?;
                let parent = match req.parent {
                    Some(p) if p.r#ref.is_some() => Some(find_account(book, Some(p), "parent")?),
                    _ => None,
                };
                let acc = book.create_account(NewAccount {
                    name: req.name,
                    account_type,
                    commodity,
                    parent,
                    code: req.code,
                    description: req.description,
                    placeholder: req.placeholder,
                })?;
                Ok(convert::pb_account(acc))
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl pb::transaction_service_server::TransactionService for Services {
    #[instrument(name = "CreateTransaction", skip_all, fields(
        date = %show_date(&req.get_ref().post_date),
        currency = %req.get_ref().currency,
        description = %req.get_ref().description,
        splits = req.get_ref().splits.len(),
        idempotency_key = %req.get_ref().idempotency_key,
    ))]
    async fn create_transaction(
        &self,
        req: Request<pb::CreateTransactionRequest>,
    ) -> Rpc<pb::Transaction> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let tx = build_transaction(book, req)?;
                Ok(convert::pb_committed(book.commit_transaction(tx)?))
            })
        })
        .await
    }

    #[instrument(name = "BatchCreateTransactions", skip_all, fields(count = req.get_ref().transactions.len()))]
    async fn batch_create_transactions(
        &self,
        req: Request<pb::BatchCreateTransactionsRequest>,
    ) -> Rpc<pb::BatchCreateTransactionsResponse> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let txs = req
                    .transactions
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        build_transaction(book, t)
                            .map_err(|e| e.context(&format!("transactions[{i}]")))
                    })
                    .collect::<gnucash::Result<Vec<_>>>()?;
                let transactions = book
                    .commit_batch(txs)?
                    .into_iter()
                    .map(convert::pb_committed)
                    .collect();
                Ok(pb::BatchCreateTransactionsResponse { transactions })
            })
        })
        .await
    }

    #[instrument(name = "GetTransaction", skip_all, fields(guid = %req.get_ref().guid))]
    async fn get_transaction(
        &self,
        req: Request<pb::GetTransactionRequest>,
    ) -> Rpc<pb::Transaction> {
        let guid = inner(req).guid;
        self.call(move |ctx| {
            ctx.read(|book| Ok(convert::pb_transaction(book.transaction(guid.parse()?)?)))
        })
        .await
    }

    #[instrument(name = "DeleteTransaction", skip_all, fields(guid = %req.get_ref().guid))]
    async fn delete_transaction(
        &self,
        req: Request<pb::DeleteTransactionRequest>,
    ) -> Rpc<pb::DeleteTransactionResponse> {
        let guid = inner(req).guid;
        self.call(move |ctx| {
            ctx.write(|book| {
                book.delete_transaction(guid.parse()?)?;
                Ok(pb::DeleteTransactionResponse {})
            })
        })
        .await
    }

    #[instrument(name = "SetReconcileState", skip_all, fields(
        split = %req.get_ref().split_guid,
        state = %req.get_ref().reconcile_state,
        date = %show_date(&req.get_ref().date_reconciled),
    ))]
    async fn set_reconcile_state(
        &self,
        req: Request<pb::SetReconcileStateRequest>,
    ) -> Rpc<pb::Split> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let split = req.split_guid.parse().map_err(at("split_guid"))?;
                let state = req.reconcile_state.parse().map_err(at("reconcile_state"))?;
                let date = convert::opt_date(req.date_reconciled, "date_reconciled")?;
                Ok(convert::pb_split(book.set_reconcile_state(
                    split,
                    state,
                    date,
                    req.confirm_unreconcile,
                )?))
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl pb::price_service_server::PriceService for Services {
    #[instrument(name = "AddPrice", skip_all, fields(
        commodity = %show_commodity(&req.get_ref().commodity),
        currency = %req.get_ref().currency,
        date = %show_date(&req.get_ref().date),
    ))]
    async fn add_price(&self, req: Request<pb::AddPriceRequest>) -> Rpc<pb::Price> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let c = req.commodity.unwrap_or_default();
                let commodity = book
                    .commodity(&c.namespace, &c.mnemonic)
                    .map_err(at("commodity"))?;
                let price = book.add_price(NewPrice {
                    commodity,
                    currency: book.currency(&req.currency).map_err(at("currency"))?,
                    date: convert::date(req.date, "date")?,
                    value: convert::numeric(req.value, "value")?,
                    price_type: req.r#type.parse::<gnucash::PriceType>()?,
                    replace_existing: req.replace_existing,
                })?;
                Ok(convert::pb_price(price))
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl pb::lot_service_server::LotService for Services {
    #[instrument(name = "ListLots", skip_all, fields(account = %show_ref(&req.get_ref().account)))]
    async fn list_lots(&self, req: Request<pb::ListLotsRequest>) -> Rpc<pb::ListLotsResponse> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.read(|book| {
                let account = find_account(book, req.account, "account")?;
                let lots = account.lots().into_iter().map(convert::pb_lot).collect();
                Ok(pb::ListLotsResponse { lots })
            })
        })
        .await
    }

    #[instrument(name = "CreateLot", skip_all, fields(
        account = %show_ref(&req.get_ref().account),
        title = %req.get_ref().title,
    ))]
    async fn create_lot(&self, req: Request<pb::CreateLotRequest>) -> Rpc<pb::Lot> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let account = find_account(book, req.account, "account")?;
                Ok(convert::pb_lot(book.create_lot(account, &req.title)?))
            })
        })
        .await
    }

    #[instrument(name = "AddSplitToLot", skip_all, fields(
        lot = %req.get_ref().lot_guid,
        split = %req.get_ref().split_guid,
    ))]
    async fn add_split_to_lot(&self, req: Request<pb::AddSplitToLotRequest>) -> Rpc<pb::Lot> {
        let req = inner(req);
        self.call(move |ctx| {
            ctx.write(|book| {
                let lot = req.lot_guid.parse().map_err(at("lot_guid"))?;
                let split = req.split_guid.parse().map_err(at("split_guid"))?;
                Ok(convert::pb_lot(book.add_split_to_lot(lot, split)?))
            })
        })
        .await
    }
}

/// Resultado de un stream `WatchEvents`, para su línea `info` al cerrarse.
#[derive(Debug)]
struct WatchSummary {
    sent: u64,
    reason: &'static str,
}

impl Summary for WatchSummary {
    fn summary(&self) -> String {
        format!("events={} closed_by={}", self.sent, self.reason)
    }
}

/// Eventos en cola hacia un cliente gRPC.
const WATCH_BUFFER: usize = 64;

#[tonic::async_trait]
impl pb::event_service_server::EventService for Services {
    type WatchEventsStream = ReceiverStream<Result<pb::Event, Status>>;

    #[instrument(name = "WatchEvents", skip_all, fields(
        entity_types = ?req.get_ref().entity_types,
    ))]
    async fn watch_events(
        &self,
        req: Request<pb::WatchEventsRequest>,
    ) -> Rpc<Self::WatchEventsStream> {
        let filter: HashSet<String> = inner(req).entity_types.into_iter().collect();
        let mut events = self.engine.subscribe();
        let (tx, rx) = mpsc::channel(WATCH_BUFFER);
        let mut shutdown = self.shutdown.clone();
        tokio::spawn(
            async move {
                let start = Instant::now();
                let mut sent = 0u64;
                let reason = loop {
                    tokio::select! {
                        () = tx.closed() => break "client",
                        _ = async { shutdown.wait_for(|stop| *stop).await.is_ok() } => break "shutdown",
                        ev = events.recv() => match ev {
                            Ok(ev) => {
                                if !filter.is_empty() && !filter.contains(&ev.entity_type) {
                                    continue;
                                }
                                let ev = convert::pb_event(&ev);
                                tracing::debug!(event = ?ev, "event");
                                if tx.send(Ok(ev)).await.is_err() {
                                    break "client";
                                }
                                sent += 1;
                            }
                            Err(RecvError::Lagged(n)) => {
                                let msg = format!("client fell behind: {n} events dropped");
                                tracing::warn!(error = %msg, "rejected");
                                let _ = tx.send(Err(Status::data_loss(msg))).await;
                                break "lagged";
                            }
                            Err(RecvError::Closed) => break "engine",
                        },
                    }
                };
                let s = WatchSummary { sent, reason };
                tracing::info!(elapsed = ?start.elapsed(), result = %s.summary(), "ok");
            }
            .in_current_span(),
        );
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}
