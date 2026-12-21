// Conversión entre mensajes protobuf y objetos del motor. Solo en el hilo del
// motor.
#pragma once

#include "gnucash/v1/gnucash.pb.h"

#include <Account.h>
#include <Split.h>
#include <Transaction.h>
#include <gnc-commodity.h>
#include <gnc-numeric.h>
#include <gnc-pricedb.h>
#include <qofbook.h>

#include <string>

namespace gcapi {

namespace pb = ::gnucash::v1;

std::string guid_str(gconstpointer instance);
GncGUID parse_guid(const std::string& s);

// Convierte a la fracción del commodity sin redondear; si no es exacto, error.
gnc_numeric to_gnc(const pb::Numeric& n, int64_t fraction, const char* field);
gnc_numeric to_gnc_free(const pb::Numeric& n, const char* field);  // sin fracción fija
void from_gnc(gnc_numeric n, pb::Numeric* out);

GDate to_gdate(const pb::Date& d, const char* field);
time64 to_time64_neutral(const pb::Date& d, const char* field);
void from_gdate(const GDate& d, pb::Date* out);

GNCAccountType to_gnc(pb::AccountType t);
pb::AccountType from_gnc(GNCAccountType t);

gnc_commodity* find_commodity(QofBook* book, const pb::CommodityRef& ref,
                              const char* field);
gnc_commodity* find_currency(QofBook* book, const std::string& iso,
                             const char* field);
Account* find_account(QofBook* book, const pb::AccountRef& ref,
                      const char* field);

void fill(const Account* acc, pb::Account* out);
void fill(const Transaction* trans, pb::Transaction* out);
void fill(const GNCPrice* price, pb::Price* out);

}  // namespace gcapi
