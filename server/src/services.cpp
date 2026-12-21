// Casos de uso. Cada RPC corre completo en el hilo del motor y valida las
// reglas (incluidas las que GnuCash solo aplica en la GUI) ANTES de hacer
// commit, de modo que nada queda a medio escribir.
#include "services.hpp"

#include "convert.hpp"
#include "errors.hpp"

#include <gnc-date.h>

#include <iostream>
#include <set>
#include <vector>

extern "C" const char* gnc_version(void);  // core-utils (header no instalado)

namespace gcapi {

namespace {

// Ejecuta fn(QofBook*) en el hilo del motor y traduce excepciones a Status.
template <typename F>
grpc::Status call(Engine& e, bool write, F&& fn) {
    try {
        return e.exec.run([&] {
            return e.session.with_book(write, [&](QofBook* book) {
                fn(book);
                return grpc::Status::OK;
            });
        });
    } catch (const ApiError& err) {
        return err.status();
    } catch (const std::exception& ex) {
        std::cerr << "internal error: " << ex.what() << std::endl;
        return grpc::Status(grpc::StatusCode::INTERNAL, ex.what());
    }
}

void require_writable(QofBook* book) {
    if (qof_book_is_readonly(book)) precondition("book is read-only");
}

// Equivale al chequeo de la GUI: no se puede escribir antes del umbral
// "días hasta solo lectura" configurado en las propiedades del libro.
void require_not_autoreadonly(QofBook* book, const GDate& post_date) {
    if (!qof_book_uses_autoreadonly(book)) return;
    GDate* limit = qof_book_get_autoreadonly_gdate(book);
    bool before = limit && g_date_compare(&post_date, limit) < 0;
    if (limit) g_date_free(limit);
    if (before)
        precondition("post date is before the book's auto-read-only threshold");
}

std::string num_str(gnc_numeric n) {
    gchar* s = gnc_numeric_to_string(n);
    std::string r = s ? s : "";
    g_free(s);
    return r;
}

}  // namespace

// ---------------------------------------------------------------- BookService

grpc::Status BookServiceImpl::GetBookInfo(grpc::ServerContext*,
                                          const pb::GetBookInfoRequest*,
                                          pb::BookInfo* out) {
    return call(e_, false, [&](QofBook* book) {
        const auto& cfg = e_.session.config();
        Account* root = gnc_book_get_root_account(book);
        out->set_uri(e_.session.public_uri());
        out->set_gnucash_version(gnc_version());
        out->set_session_mode(cfg.mode == SessionMode::Persistent ? "persistent"
                                                                  : "per-request");
        out->set_read_only(cfg.read_only);
        out->set_root_account_guid(guid_str(root));
        out->set_account_count(gnc_account_n_descendants(root));
    });
}

// ---------------------------------------------------------------- AccountService

grpc::Status AccountServiceImpl::ListAccounts(grpc::ServerContext*,
                                              const pb::ListAccountsRequest* req,
                                              pb::ListAccountsResponse* out) {
    return call(e_, false, [&](QofBook* book) {
        GList* all = gnc_account_get_descendants_sorted(gnc_book_get_root_account(book));
        for (GList* n = all; n; n = n->next) {
            auto* acc = static_cast<Account*>(n->data);
            if (!req->include_hidden() && xaccAccountGetHidden(acc)) continue;
            fill(acc, out->add_accounts());
        }
        g_list_free(all);
    });
}

grpc::Status AccountServiceImpl::GetAccount(grpc::ServerContext*,
                                            const pb::GetAccountRequest* req,
                                            pb::Account* out) {
    return call(e_, false, [&](QofBook* book) {
        fill(find_account(book, req->account(), "account"), out);
    });
}

grpc::Status AccountServiceImpl::CreateAccount(grpc::ServerContext*,
                                               const pb::CreateAccountRequest* req,
                                               pb::Account* out) {
    return call(e_, true, [&](QofBook* book) {
        require_writable(book);

        const std::string& name = req->name();
        if (name.empty()) invalid("name is required");
        if (name.find(gnc_get_account_separator_string()) != std::string::npos)
            invalid(std::string("name must not contain the account separator '") +
                    gnc_get_account_separator_string() + "'");

        GNCAccountType type = to_gnc(req->type());
        if (type == ACCT_TYPE_INVALID || type == ACCT_TYPE_ROOT)
            invalid("type is required and cannot be ROOT");

        gnc_commodity* commodity = find_commodity(book, req->commodity(), "commodity");

        Account* parent = gnc_book_get_root_account(book);
        if (req->parent().ref_case() != pb::AccountRef::REF_NOT_SET) {
            parent = find_account(book, req->parent(), "parent");
            // Regla de la GUI: tipos de padre e hijo compatibles.
            if (!xaccAccountTypesCompatible(xaccAccountGetType(parent), type))
                invalid(std::string("account type ") + xaccAccountTypeEnumAsString(type) +
                        " is not compatible with parent type " +
                        xaccAccountTypeEnumAsString(xaccAccountGetType(parent)));
        }

        // Regla de la GUI: no puede haber dos hermanos con el mismo nombre.
        GList* children = gnc_account_get_children(parent);
        bool dup = false;
        for (GList* n = children; n && !dup; n = n->next)
            dup = name == (xaccAccountGetName(static_cast<Account*>(n->data)) ?: "");
        g_list_free(children);
        if (dup)
            throw ApiError(grpc::StatusCode::ALREADY_EXISTS,
                           "an account named '" + name + "' already exists there");

        Account* acc = xaccMallocAccount(book);
        xaccAccountBeginEdit(acc);
        xaccAccountSetName(acc, name.c_str());
        xaccAccountSetType(acc, type);
        xaccAccountSetCommodity(acc, commodity);
        xaccAccountSetCode(acc, req->code().c_str());
        xaccAccountSetDescription(acc, req->description().c_str());
        xaccAccountSetPlaceholder(acc, req->placeholder());
        gnc_account_append_child(parent, acc);
        xaccAccountCommitEdit(acc);

        fill(acc, out);
    });
}

// ---------------------------------------------------------------- TransactionService

namespace {

struct ValidSplit {
    Account* account;
    gnc_numeric value;
    gnc_numeric amount;
    const pb::SplitInput* input;
};

}  // namespace

grpc::Status TransactionServiceImpl::CreateTransaction(
    grpc::ServerContext*, const pb::CreateTransactionRequest* req, pb::Transaction* out) {
    return call(e_, true, [&](QofBook* book) {
        require_writable(book);

        // ---- validación completa antes de tocar el libro
        gnc_commodity* currency = find_currency(book, req->currency(), "currency");
        GDate post_date = to_gdate(req->post_date(), "post_date");
        require_not_autoreadonly(book, post_date);

        if (req->splits_size() < 2) invalid("a transaction needs at least 2 splits");

        const int64_t cur_frac = gnc_commodity_get_fraction(currency);
        gnc_numeric total = gnc_numeric_zero();
        std::vector<ValidSplit> splits;

        for (int i = 0; i < req->splits_size(); ++i) {
            const auto& in = req->splits(i);
            const std::string f = "splits[" + std::to_string(i) + "]";

            Account* acc = find_account(book, in.account(), (f + ".account").c_str());
            if (xaccAccountGetPlaceholder(acc))
                precondition(f + ": account is a placeholder and cannot hold splits");

            if (!in.has_value()) invalid(f + ".value is required");
            gnc_numeric value = to_gnc(in.value(), cur_frac, (f + ".value").c_str());

            gnc_commodity* acc_comm = xaccAccountGetCommodity(acc);
            gnc_numeric amount;
            if (gnc_commodity_equal(acc_comm, currency)) {
                amount = value;
                if (in.has_amount() &&
                    !gnc_numeric_equal(to_gnc(in.amount(), cur_frac, (f + ".amount").c_str()),
                                       value))
                    invalid(f + ": amount must equal value when the account uses the "
                                "transaction currency");
            } else {
                if (!in.has_amount())
                    invalid(f + ".amount is required: account commodity " +
                            gnc_commodity_get_mnemonic(acc_comm) + " differs from " +
                            req->currency());
                amount = to_gnc(in.amount(), gnc_commodity_get_fraction(acc_comm),
                                (f + ".amount").c_str());
                if (gnc_numeric_zero_p(amount) != gnc_numeric_zero_p(value) ||
                    gnc_numeric_negative_p(amount) != gnc_numeric_negative_p(value))
                    invalid(f + ": amount and value must have the same sign");
            }

            total = gnc_numeric_add(total, value, cur_frac, GNC_HOW_RND_NEVER);
            splits.push_back({acc, value, amount, &in});
        }

        if (!gnc_numeric_zero_p(total))
            invalid("transaction is unbalanced by " + num_str(total) + " " +
                    req->currency() + " (sum of split values must be 0)");

        // ---- escritura: un solo ciclo BeginEdit/CommitEdit
        Transaction* trans = xaccMallocTransaction(book);
        xaccTransBeginEdit(trans);
        xaccTransSetCurrency(trans, currency);
        xaccTransSetDatePostedGDate(trans, post_date);
        xaccTransSetDateEnteredSecs(trans, gnc_time(nullptr));
        xaccTransSetNum(trans, req->num().c_str());
        xaccTransSetDescription(trans, req->description().c_str());
        if (!req->notes().empty()) xaccTransSetNotes(trans, req->notes().c_str());

        for (const auto& vs : splits) {
            Split* s = xaccMallocSplit(book);
            xaccSplitSetParent(s, trans);
            xaccSplitSetAccount(s, vs.account);  // antes del amount (usa su fracción)
            xaccSplitSetValue(s, vs.value);
            xaccSplitSetAmount(s, vs.amount);
            xaccSplitSetMemo(s, vs.input->memo().c_str());
            if (!vs.input->action().empty())
                xaccSplitSetAction(s, vs.input->action().c_str());
        }
        xaccTransCommitEdit(trans);

        fill(trans, out);
    });
}

grpc::Status TransactionServiceImpl::GetTransaction(grpc::ServerContext*,
                                                    const pb::GetTransactionRequest* req,
                                                    pb::Transaction* out) {
    return call(e_, false, [&](QofBook* book) {
        GncGUID g = parse_guid(req->guid());
        Transaction* t = xaccTransLookup(&g, book);
        if (!t) not_found("transaction " + req->guid() + " not found");
        fill(t, out);
    });
}

grpc::Status TransactionServiceImpl::DeleteTransaction(
    grpc::ServerContext*, const pb::DeleteTransactionRequest* req,
    pb::DeleteTransactionResponse*) {
    return call(e_, true, [&](QofBook* book) {
        require_writable(book);
        GncGUID g = parse_guid(req->guid());
        Transaction* t = xaccTransLookup(&g, book);
        if (!t) not_found("transaction " + req->guid() + " not found");

        // Reglas que la GUI aplica antes de borrar.
        if (const char* why = xaccTransGetReadOnly(t))
            precondition(std::string("transaction is read-only: ") + why);
        if (xaccTransIsReadonlyByPostedDate(t))
            precondition("transaction is before the book's auto-read-only threshold");
        if (xaccTransHasReconciledSplits(t))
            precondition("transaction has reconciled splits");

        xaccTransBeginEdit(t);
        xaccTransDestroy(t);
        xaccTransCommitEdit(t);
    });
}

// ---------------------------------------------------------------- PriceService

grpc::Status PriceServiceImpl::AddPrice(grpc::ServerContext*,
                                        const pb::AddPriceRequest* req, pb::Price* out) {
    return call(e_, true, [&](QofBook* book) {
        require_writable(book);
        static const std::set<std::string> kTypes = {"last", "bid", "ask", "nav",
                                                      "transaction", "unknown"};

        gnc_commodity* comm = find_commodity(book, req->commodity(), "commodity");
        gnc_commodity* cur = find_currency(book, req->currency(), "currency");
        if (gnc_commodity_equal(comm, cur))
            invalid("commodity and currency must differ");
        if (!req->has_value()) invalid("value is required");
        gnc_numeric value = to_gnc_free(req->value(), "value");
        if (!gnc_numeric_positive_p(value)) invalid("value must be > 0");
        std::string type = req->type().empty() ? "last" : req->type();
        if (!kTypes.count(type)) invalid("unknown price type '" + type + "'");
        time64 when = to_time64_neutral(req->date(), "date");

        GNCPrice* p = gnc_price_create(book);
        gnc_price_begin_edit(p);
        gnc_price_set_commodity(p, comm);
        gnc_price_set_currency(p, cur);
        gnc_price_set_time64(p, when);
        gnc_price_set_source(p, PRICE_SOURCE_USER_PRICE);
        gnc_price_set_typestr(p, type.c_str());
        gnc_price_set_value(p, value);
        gnc_price_commit_edit(p);

        bool added = gnc_pricedb_add_price(gnc_pricedb_get_db(book), p);
        if (added) fill(p, out);
        gnc_price_unref(p);
        if (!added)
            precondition("price rejected by the price database (a price for that "
                         "day from a higher-priority source may already exist)");
    });
}

}  // namespace gcapi
