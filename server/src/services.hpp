#pragma once

#include "book_session.hpp"
#include "engine_executor.hpp"
#include "gnucash/v1/gnucash.grpc.pb.h"

namespace gcapi {

namespace pb = ::gnucash::v1;

// Contexto compartido por todos los servicios.
struct Engine {
    EngineExecutor& exec;
    BookSession& session;
};

class BookServiceImpl final : public pb::BookService::Service {
public:
    explicit BookServiceImpl(Engine e) : e_(e) {}
    grpc::Status GetBookInfo(grpc::ServerContext*, const pb::GetBookInfoRequest*,
                             pb::BookInfo*) override;

private:
    Engine e_;
};

class AccountServiceImpl final : public pb::AccountService::Service {
public:
    explicit AccountServiceImpl(Engine e) : e_(e) {}
    grpc::Status ListAccounts(grpc::ServerContext*, const pb::ListAccountsRequest*,
                              pb::ListAccountsResponse*) override;
    grpc::Status GetAccount(grpc::ServerContext*, const pb::GetAccountRequest*,
                            pb::Account*) override;
    grpc::Status CreateAccount(grpc::ServerContext*, const pb::CreateAccountRequest*,
                               pb::Account*) override;

private:
    Engine e_;
};

class TransactionServiceImpl final : public pb::TransactionService::Service {
public:
    explicit TransactionServiceImpl(Engine e) : e_(e) {}
    grpc::Status CreateTransaction(grpc::ServerContext*,
                                   const pb::CreateTransactionRequest*,
                                   pb::Transaction*) override;
    grpc::Status GetTransaction(grpc::ServerContext*, const pb::GetTransactionRequest*,
                                pb::Transaction*) override;
    grpc::Status DeleteTransaction(grpc::ServerContext*,
                                   const pb::DeleteTransactionRequest*,
                                   pb::DeleteTransactionResponse*) override;

private:
    Engine e_;
};

class PriceServiceImpl final : public pb::PriceService::Service {
public:
    explicit PriceServiceImpl(Engine e) : e_(e) {}
    grpc::Status AddPrice(grpc::ServerContext*, const pb::AddPriceRequest*,
                          pb::Price*) override;

private:
    Engine e_;
};

}  // namespace gcapi
