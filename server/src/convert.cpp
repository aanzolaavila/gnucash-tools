#include "convert.hpp"

#include "errors.hpp"

#include <gnc-date.h>
#include <guid.h>

namespace gcapi {

std::string guid_str(gconstpointer instance) {
    char buf[GUID_ENCODING_LENGTH + 1];
    guid_to_string_buff(qof_entity_get_guid(instance), buf);
    return buf;
}

GncGUID parse_guid(const std::string& s) {
    GncGUID g;
    if (s.size() != GUID_ENCODING_LENGTH || !string_to_guid(s.c_str(), &g))
        invalid("invalid GUID '" + s + "' (expected 32 hex chars)");
    return g;
}

static gnc_numeric checked(const pb::Numeric& n, const char* field) {
    if (n.denom() <= 0)
        invalid(std::string(field) + ": denom must be > 0");
    return gnc_numeric_create(n.num(), n.denom());
}

gnc_numeric to_gnc(const pb::Numeric& n, int64_t fraction, const char* field) {
    gnc_numeric v = checked(n, field);
    gnc_numeric r = gnc_numeric_convert(v, fraction, GNC_HOW_RND_NEVER);
    if (gnc_numeric_check(r) != GNC_ERROR_OK)
        invalid(std::string(field) + ": " + std::to_string(n.num()) + "/" +
                std::to_string(n.denom()) +
                " cannot be represented exactly with fraction 1/" +
                std::to_string(fraction));
    return r;
}

gnc_numeric to_gnc_free(const pb::Numeric& n, const char* field) {
    return checked(n, field);
}

void from_gnc(gnc_numeric n, pb::Numeric* out) {
    out->set_num(n.num);
    out->set_denom(n.denom);
}

GDate to_gdate(const pb::Date& d, const char* field) {
    if (!g_date_valid_dmy(static_cast<GDateDay>(d.day()),
                          static_cast<GDateMonth>(d.month()),
                          static_cast<GDateYear>(d.year())))
        invalid(std::string(field) + ": invalid date");
    GDate g;
    g_date_clear(&g, 1);
    g_date_set_dmy(&g, d.day(), static_cast<GDateMonth>(d.month()), d.year());
    return g;
}

time64 to_time64_neutral(const pb::Date& d, const char* field) {
    to_gdate(d, field);  // valida
    return gnc_dmy2time64_neutral(d.day(), d.month(), d.year());
}

void from_gdate(const GDate& d, pb::Date* out) {
    if (!g_date_valid(&d)) return;
    out->set_year(g_date_get_year(&d));
    out->set_month(g_date_get_month(&d));
    out->set_day(g_date_get_day(&d));
}

// pb::AccountType = GNCAccountType + 1 para ACCT_TYPE_BANK..ACCT_TYPE_TRADING.
GNCAccountType to_gnc(pb::AccountType t) {
    int v = static_cast<int>(t);
    if (v < 1 || v > ACCT_TYPE_TRADING + 1) return ACCT_TYPE_INVALID;
    return static_cast<GNCAccountType>(v - 1);
}

pb::AccountType from_gnc(GNCAccountType t) {
    switch (t) {
        case ACCT_TYPE_CHECKING:
        case ACCT_TYPE_SAVINGS:
        case ACCT_TYPE_MONEYMRKT: return pb::ACCOUNT_TYPE_BANK;
        case ACCT_TYPE_CREDITLINE: return pb::ACCOUNT_TYPE_CREDIT;
        default: break;
    }
    if (t < ACCT_TYPE_BANK || t > ACCT_TYPE_TRADING)
        return pb::ACCOUNT_TYPE_UNSPECIFIED;
    return static_cast<pb::AccountType>(static_cast<int>(t) + 1);
}

gnc_commodity* find_commodity(QofBook* book, const pb::CommodityRef& ref,
                              const char* field) {
    if (ref.namespace_().empty() || ref.mnemonic().empty())
        invalid(std::string(field) + ": namespace and mnemonic are required");
    auto* c = gnc_commodity_table_lookup(gnc_commodity_table_get_table(book),
                                         ref.namespace_().c_str(),
                                         ref.mnemonic().c_str());
    if (!c)
        not_found(std::string(field) + ": commodity " + ref.namespace_() + ":" +
                  ref.mnemonic() + " not found");
    return c;
}

gnc_commodity* find_currency(QofBook* book, const std::string& iso,
                             const char* field) {
    pb::CommodityRef ref;
    ref.set_namespace_(GNC_COMMODITY_NS_CURRENCY);
    ref.set_mnemonic(iso);
    auto* c = find_commodity(book, ref, field);
    if (!gnc_commodity_is_currency(c))
        invalid(std::string(field) + ": " + iso + " is not a currency");
    return c;
}

Account* find_account(QofBook* book, const pb::AccountRef& ref,
                      const char* field) {
    Account* acc = nullptr;
    std::string label;
    switch (ref.ref_case()) {
        case pb::AccountRef::kGuid: {
            GncGUID g = parse_guid(ref.guid());
            acc = xaccAccountLookup(&g, book);
            label = ref.guid();
            break;
        }
        case pb::AccountRef::kFullName:
            acc = gnc_account_lookup_by_full_name(gnc_book_get_root_account(book),
                                                  ref.full_name().c_str());
            label = ref.full_name();
            break;
        default:
            invalid(std::string(field) + ": guid or full_name is required");
    }
    if (!acc) not_found(std::string(field) + ": account '" + label + "' not found");
    return acc;
}

void fill(const Account* acc, pb::Account* out) {
    out->set_guid(guid_str(acc));
    out->set_name(xaccAccountGetName(acc) ?: "");
    gchar* full = gnc_account_get_full_name(acc);
    out->set_full_name(full ? full : "");
    g_free(full);
    out->set_type(from_gnc(xaccAccountGetType(acc)));
    if (auto* c = xaccAccountGetCommodity(acc)) {
        out->mutable_commodity()->set_namespace_(gnc_commodity_get_namespace(c));
        out->mutable_commodity()->set_mnemonic(gnc_commodity_get_mnemonic(c));
    }
    Account* parent = gnc_account_get_parent(acc);
    if (parent && xaccAccountGetType(parent) != ACCT_TYPE_ROOT)
        out->set_parent_guid(guid_str(parent));
    out->set_code(xaccAccountGetCode(acc) ?: "");
    out->set_description(xaccAccountGetDescription(acc) ?: "");
    out->set_placeholder(xaccAccountGetPlaceholder(acc));
    out->set_hidden(xaccAccountGetHidden(acc));
    from_gnc(xaccAccountGetBalance(acc), out->mutable_balance());
}

void fill(const Transaction* trans, pb::Transaction* out) {
    out->set_guid(guid_str(trans));
    from_gdate(xaccTransGetDatePostedGDate(trans), out->mutable_post_date());
    if (auto* c = xaccTransGetCurrency(trans))
        out->set_currency(gnc_commodity_get_mnemonic(c));
    out->set_num(xaccTransGetNum(trans) ?: "");
    out->set_description(xaccTransGetDescription(trans) ?: "");
    out->set_notes(xaccTransGetNotes(trans) ?: "");
    for (GList* n = xaccTransGetSplitList(trans); n; n = n->next) {
        auto* s = static_cast<Split*>(n->data);
        auto* ps = out->add_splits();
        ps->set_guid(guid_str(s));
        if (Account* a = xaccSplitGetAccount(s)) {
            ps->set_account_guid(guid_str(a));
            gchar* full = gnc_account_get_full_name(a);
            ps->set_account_full_name(full ? full : "");
            g_free(full);
        }
        from_gnc(xaccSplitGetValue(s), ps->mutable_value());
        from_gnc(xaccSplitGetAmount(s), ps->mutable_amount());
        ps->set_memo(xaccSplitGetMemo(s) ?: "");
        ps->set_action(xaccSplitGetAction(s) ?: "");
        ps->set_reconcile_state(std::string(1, xaccSplitGetReconcile(s)));
    }
}

void fill(const GNCPrice* p, pb::Price* out) {
    out->set_guid(guid_str(p));
    auto* c = gnc_price_get_commodity(p);
    out->mutable_commodity()->set_namespace_(gnc_commodity_get_namespace(c));
    out->mutable_commodity()->set_mnemonic(gnc_commodity_get_mnemonic(c));
    out->set_currency(gnc_commodity_get_mnemonic(gnc_price_get_currency(p)));
    from_gdate(time64_to_gdate(gnc_price_get_time64(p)), out->mutable_date());
    from_gnc(gnc_price_get_value(p), out->mutable_value());
    out->set_source(gnc_price_get_source_string(p) ?: "");
    out->set_type(gnc_price_get_typestr(p) ?: "");
}

}  // namespace gcapi
