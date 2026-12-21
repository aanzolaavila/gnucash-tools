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

/* Módulo de negocios: clientes, proveedores, facturas y pagos. */
#include <gncAddress.h>
#include <gncCustomer.h>
#include <gncVendor.h>
#include <gncEntry.h>
#include <gncInvoice.h>
#include <gncOwner.h>

#include <glib-object.h>

/* core-utils no instala sus headers; declaraciones tomadas de gnc-version.h */
const char *gnc_version(void);

/* Símbolos exportados por libgnc-engine cuyos headers no se instalan.
 * Prototipos copiados de GnuCash 5.14 (libgnucash/engine/qofinstance-p.h). */
void qof_instance_set_kvp (QofInstance *, GValue const * value, unsigned count, ...);
void qof_instance_get_kvp (QofInstance *, GValue * value, unsigned count, ...);

/* Lotes: libgnucash 5.14 exporta estos símbolos pero no instala gnc-lot.h.
 * Prototipos copiados de libgnucash/engine/gnc-lot.h. */
GNCLot *gnc_lot_new (QofBook *);
GNCLot *gnc_lot_lookup (const GncGUID *guid, QofBook *book);
void gnc_lot_begin_edit (GNCLot *lot);
void gnc_lot_commit_edit (GNCLot *lot);
void gnc_lot_add_split (GNCLot *, Split *);
SplitList *gnc_lot_get_split_list (const GNCLot *);
Account *gnc_lot_get_account (const GNCLot *);
gnc_numeric gnc_lot_get_balance (GNCLot *);
gboolean gnc_lot_is_closed (GNCLot *);
const char *gnc_lot_get_title (const GNCLot *);
void gnc_lot_set_title (GNCLot *, const char *);
