/* Headers del motor de GnuCash que expone gnucash-sys. Solo headers C (.h). */
#include <gnc-engine.h>
#include <qof.h>
#include <qofsession.h>
#include <qofbook.h>
#include <qoflog.h>
#include <guid.h>
#include <gnc-date.h>
#include <gnc-numeric.h>
#include <gnc-commodity.h>
#include <gnc-pricedb.h>
#include <Account.h>
#include <Transaction.h>
#include <Split.h>

/* core-utils no instala sus headers; declaraciones tomadas de gnc-version.h */
const char *gnc_version(void);
