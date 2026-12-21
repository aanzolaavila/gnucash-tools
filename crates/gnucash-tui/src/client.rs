//! Cliente gRPC: envuelve los stubs generados con las llamadas que usa la TUI.
use tonic::transport::Channel;

use crate::pb::account_service_client::AccountServiceClient;
use crate::pb::book_service_client::BookServiceClient;
use crate::pb::transaction_service_client::TransactionServiceClient;
use crate::pb::{
    Account, AccountRef, AccountRegister, BookInfo, CreateTransactionRequest,
    DeleteTransactionRequest, GetAccountRegisterRequest, GetBookInfoRequest, ListAccountsRequest,
    Transaction, account_ref,
};

#[derive(Debug, Clone)]
pub struct Client {
    book: BookServiceClient<Channel>,
    accounts: AccountServiceClient<Channel>,
    transactions: TransactionServiceClient<Channel>,
}

/// Mensaje legible de un error gRPC.
pub fn describe(e: &tonic::Status) -> String {
    format!("{:?}: {}", e.code(), e.message())
}

impl Client {
    pub async fn connect(addr: &str) -> Result<Self, tonic::transport::Error> {
        let channel = Channel::from_shared(addr.to_string())
            .expect("dirección inválida")
            .connect()
            .await?;
        Ok(Self {
            book: BookServiceClient::new(channel.clone()),
            accounts: AccountServiceClient::new(channel.clone()),
            transactions: TransactionServiceClient::new(channel),
        })
    }

    pub async fn book_info(&mut self) -> Result<BookInfo, tonic::Status> {
        Ok(self
            .book
            .get_book_info(GetBookInfoRequest {})
            .await?
            .into_inner())
    }

    pub async fn list_accounts(&mut self) -> Result<Vec<Account>, tonic::Status> {
        let req = ListAccountsRequest {
            include_hidden: false,
        };
        Ok(self
            .accounts
            .list_accounts(req)
            .await?
            .into_inner()
            .accounts)
    }

    pub async fn register(&mut self, guid: &str) -> Result<AccountRegister, tonic::Status> {
        let req = GetAccountRegisterRequest {
            account: Some(AccountRef {
                r#ref: Some(account_ref::Ref::Guid(guid.to_string())),
            }),
            ..Default::default()
        };
        Ok(self.accounts.get_account_register(req).await?.into_inner())
    }

    pub async fn create_transaction(
        &mut self,
        req: CreateTransactionRequest,
    ) -> Result<Transaction, tonic::Status> {
        Ok(self
            .transactions
            .create_transaction(req)
            .await?
            .into_inner())
    }

    pub async fn delete_transaction(&mut self, guid: &str) -> Result<(), tonic::Status> {
        let req = DeleteTransactionRequest {
            guid: guid.to_string(),
        };
        self.transactions.delete_transaction(req).await?;
        Ok(())
    }
}
