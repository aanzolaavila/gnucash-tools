//! Implementación de los servicios gRPC. Cada RPC es un closure que corre
//! completo en el hilo del motor; aquí no hay ni una línea de `unsafe`.
use std::sync::Arc;

use gnucash::{Engine, NewAccount, NewPrice, PostableAccount, SessionMode, SplitInput, TxBuilder};
use tonic::{Request, Response, Status};

use crate::convert::{self, find_account};
use crate::error::{at, to_status};
use crate::pb;

type Rpc<T> = Result<Response<T>, Status>;

#[derive(Debug, Clone)]
pub struct Services {
    engine: Arc<Engine>,
}

impl Services {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }

    async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut gnucash::EngineCtx) -> gnucash::Result<T> + Send + 'static,
    ) -> Rpc<T> {
        self.engine
            .run_async(f)
            .await
            .map(Response::new)
            .map_err(to_status)
    }
}

#[tonic::async_trait]
impl pb::book_service_server::BookService for Services {
    async fn get_book_info(&self, _: Request<pb::GetBookInfoRequest>) -> Rpc<pb::BookInfo> {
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
    async fn list_accounts(
        &self,
        req: Request<pb::ListAccountsRequest>,
    ) -> Rpc<pb::ListAccountsResponse> {
        let include_hidden = req.into_inner().include_hidden;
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

    async fn get_account(&self, req: Request<pb::GetAccountRequest>) -> Rpc<pb::Account> {
        let req = req.into_inner();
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

    async fn create_account(&self, req: Request<pb::CreateAccountRequest>) -> Rpc<pb::Account> {
        let req = req.into_inner();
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
    async fn create_transaction(
        &self,
        req: Request<pb::CreateTransactionRequest>,
    ) -> Rpc<pb::Transaction> {
        let req = req.into_inner();
        self.call(move |ctx| {
            ctx.write(|book| {
                let currency = book.currency(&req.currency).map_err(at("currency"))?;
                let post_date = convert::date(req.post_date, "post_date")?;
                let mut tx = TxBuilder::new(currency, post_date)
                    .num(req.num)
                    .description(req.description)
                    .notes(req.notes);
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
                let t = book.commit_transaction(tx.balance()?)?;
                Ok(convert::pb_transaction(t))
            })
        })
        .await
    }

    async fn get_transaction(
        &self,
        req: Request<pb::GetTransactionRequest>,
    ) -> Rpc<pb::Transaction> {
        let guid = req.into_inner().guid;
        self.call(move |ctx| {
            ctx.read(|book| Ok(convert::pb_transaction(book.transaction(guid.parse()?)?)))
        })
        .await
    }

    async fn delete_transaction(
        &self,
        req: Request<pb::DeleteTransactionRequest>,
    ) -> Rpc<pb::DeleteTransactionResponse> {
        let guid = req.into_inner().guid;
        self.call(move |ctx| {
            ctx.write(|book| {
                book.delete_transaction(guid.parse()?)?;
                Ok(pb::DeleteTransactionResponse {})
            })
        })
        .await
    }
}

#[tonic::async_trait]
impl pb::price_service_server::PriceService for Services {
    async fn add_price(&self, req: Request<pb::AddPriceRequest>) -> Rpc<pb::Price> {
        let req = req.into_inner();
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
                })?;
                Ok(convert::pb_price(price))
            })
        })
        .await
    }
}
