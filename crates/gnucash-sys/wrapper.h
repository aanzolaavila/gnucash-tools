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
/* Transacciones programadas y presupuestos */
#include <Recurrence.h>
#include <SchedXaction.h>
#include <SX-book.h>
#include <gnc-budget.h>

#include <glib-object.h>

/* core-utils no instala sus headers; declaraciones tomadas de gnc-version.h */
const char *gnc_version(void);

/* Símbolos exportados por libgnc-engine cuyos headers no se instalan.
 * Prototipos copiados de GnuCash 5.14 (libgnucash/engine/qofinstance-p.h). */
void qof_instance_set_kvp (QofInstance *, GValue const * value, unsigned count, ...);
void qof_instance_get_kvp (QofInstance *, GValue * value, unsigned count, ...);
