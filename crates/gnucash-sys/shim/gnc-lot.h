/* GnuCash 5.14 no instala gnc-lot.h, pero gncInvoice.h y gncOwner.h lo
 * incluyen. Este reemplazo mínimo declara solo lo que usa el wrapper;
 * prototipos copiados de libgnucash/engine/gnc-lot.h (exportados por
 * libgnc-engine). GNCLot ya está definido en gnc-engine.h. */
#ifndef GNC_LOT_H
#define GNC_LOT_H
#include <gnc-engine.h>
#include <gnc-numeric.h>

gnc_numeric gnc_lot_get_balance (GNCLot *);
gboolean gnc_lot_is_closed (GNCLot *);
#endif
