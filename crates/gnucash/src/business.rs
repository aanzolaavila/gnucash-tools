//! Módulo de negocios de GnuCash: clientes, proveedores, facturas y pagos.
//!
//! Se usa la lógica original del motor (`gncInvoicePostToAccount`,
//! `gncOwnerApplyPaymentSecs`), así que las transacciones, los lotes y los
//! saldos de A/R y A/P quedan exactamente como los deja la GUI.
//!
//! Las facturas de un cliente son *invoices* y las de un proveedor son
//! *bills*: el tipo lo decide el dueño.
use std::ffi::CStr;
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::{Account, PostableAccount};
use crate::book::{Book, Mode, Writable};
use crate::commodity::{Commodity, Currency, Money};
use crate::error::{Error, Result};
use crate::ffi;
use crate::transaction::Transaction;
use crate::types::{AccountType, Date, Guid, Numeric};

const ID_CUSTOMER: &CStr = c"gncCustomer";
const ID_VENDOR: &CStr = c"gncVendor";
const ID_INVOICE: &CStr = c"gncInvoice";

/// Busca una instancia por GUID en la colección `id` (los `gnc*Lookup` del
/// motor son `static inline` y no se exportan).
///
/// # Safety
/// `book` debe ser un libro vivo en este hilo.
unsafe fn lookup(book: *mut sys::QofBook, id: &CStr, guid: Guid) -> *mut sys::QofInstance {
    let g = guid.to_sys();
    // SAFETY: libro vivo (contrato); GUID local válido.
    unsafe {
        let col = sys::qof_book_get_collection(book, id.as_ptr());
        sys::qof_collection_lookup_entity(col, &g)
    }
}

/// Moneda de un puntero a commodity del libro.
///
/// # Safety
/// `p` debe ser nulo o un commodity vivo del libro prestado por `'b`.
unsafe fn currency_of<'b>(p: *mut sys::gnc_commodity) -> Option<Currency<'b>> {
    // SAFETY: contrato de la función.
    unsafe { Commodity::from_raw(p) }.and_then(|c| Currency::try_from(c).ok())
}

macro_rules! party {
    ($(#[$doc:meta])* $name:ident, $sys:ty, $kind:literal,
     id: $get_id:ident, name: $get_name:ident, notes: $get_notes:ident,
     currency: $get_cur:ident, active: $get_active:ident, addr: $get_addr:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq)]
        pub struct $name<'b> {
            ptr: NonNull<$sys>,
            _b: PhantomData<(&'b (), *mut ())>,
        }

        impl<'b> $name<'b> {
            /// # Safety
            /// `p` debe ser nulo o una instancia viva del libro prestado por `'b`.
            pub(crate) unsafe fn from_raw(p: *mut $sys) -> Option<Self> {
                NonNull::new(p).map(|ptr| Self { ptr, _b: PhantomData })
            }
            pub(crate) fn raw(self) -> *mut $sys {
                self.ptr.as_ptr()
            }
            pub fn guid(self) -> Guid {
                // SAFETY: instancia viva; es un QofInstance.
                unsafe { Guid::of(self.raw().cast()) }
            }
            /// Identificador visible (p. ej. `000001`), único por tipo.
            pub fn id(self) -> String {
                // SAFETY: instancia viva; se copia la cadena.
                unsafe { ffi::copy_str(sys::$get_id(self.raw())) }
            }
            pub fn name(self) -> String {
                // SAFETY: instancia viva; se copia la cadena.
                unsafe { ffi::copy_str(sys::$get_name(self.raw())) }
            }
            pub fn notes(self) -> String {
                // SAFETY: instancia viva; se copia la cadena.
                unsafe { ffi::copy_str(sys::$get_notes(self.raw())) }
            }
            pub fn currency(self) -> Option<Currency<'b>> {
                // SAFETY: instancia viva; la moneda es del mismo libro.
                unsafe { currency_of(sys::$get_cur(self.raw())) }
            }
            pub fn is_active(self) -> bool {
                // SAFETY: instancia viva.
                unsafe { sys::$get_active(self.raw()) != 0 }
            }
            /// Correo de la dirección de facturación.
            pub fn email(self) -> String {
                // SAFETY: instancia viva; la dirección le pertenece y existe siempre.
                unsafe {
                    let a = sys::$get_addr(self.raw());
                    if a.is_null() {
                        return String::new();
                    }
                    ffi::copy_str(sys::gncAddressGetEmail(a))
                }
            }
            /// Saldo abierto (lo que se debe), en su moneda.
            pub fn balance(self) -> Numeric {
                Owner::from(self).balance()
            }
        }

        impl fmt::Debug for $name<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($kind, "({} {})"), self.id(), self.name())
            }
        }
    };
}

party!(
    /// Cliente (`GncCustomer`). Handle `Copy`, `!Send`, atado al libro.
    Customer, sys::GncCustomer, "Customer",
    id: gncCustomerGetID, name: gncCustomerGetName, notes: gncCustomerGetNotes,
    currency: gncCustomerGetCurrency, active: gncCustomerGetActive, addr: gncCustomerGetAddr
);
party!(
    /// Proveedor (`GncVendor`). Handle `Copy`, `!Send`, atado al libro.
    Vendor, sys::GncVendor, "Vendor",
    id: gncVendorGetID, name: gncVendorGetName, notes: gncVendorGetNotes,
    currency: gncVendorGetCurrency, active: gncVendorGetActive, addr: gncVendorGetAddr
);

/// Dueño de una factura o de un pago.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Owner<'b> {
    Customer(Customer<'b>),
    Vendor(Vendor<'b>),
}

impl<'b> From<Customer<'b>> for Owner<'b> {
    fn from(c: Customer<'b>) -> Self {
        Self::Customer(c)
    }
}
impl<'b> From<Vendor<'b>> for Owner<'b> {
    fn from(v: Vendor<'b>) -> Self {
        Self::Vendor(v)
    }
}

impl<'b> Owner<'b> {
    /// `GncOwner` por valor (es un struct plano: tipo + puntero).
    fn to_sys(self) -> sys::GncOwner {
        // SAFETY: GncOwner es POD (enum + union de punteros); el cero es válido
        // y gncOwnerInit* lo llena por completo.
        let mut o: sys::GncOwner = unsafe { std::mem::zeroed() };
        // SAFETY: instancias vivas.
        unsafe {
            match self {
                Self::Customer(c) => sys::gncOwnerInitCustomer(&mut o, c.raw()),
                Self::Vendor(v) => sys::gncOwnerInitVendor(&mut o, v.raw()),
            }
        }
        o
    }

    /// # Safety
    /// `o` debe ser nulo o un `GncOwner` válido cuyo dueño vive en el libro `'b`.
    unsafe fn from_sys(o: *const sys::GncOwner) -> Option<Self> {
        if o.is_null() {
            return None;
        }
        // SAFETY: contrato de la función.
        unsafe {
            let o = sys::gncOwnerGetEndOwner(o);
            match sys::gncOwnerGetType(o) {
                sys::GNC_OWNER_CUSTOMER => {
                    Customer::from_raw(sys::gncOwnerGetCustomer(o)).map(Self::Customer)
                }
                sys::GNC_OWNER_VENDOR => {
                    Vendor::from_raw(sys::gncOwnerGetVendor(o)).map(Self::Vendor)
                }
                _ => None,
            }
        }
    }

    pub fn guid(self) -> Guid {
        match self {
            Self::Customer(c) => c.guid(),
            Self::Vendor(v) => v.guid(),
        }
    }
    pub fn name(self) -> String {
        match self {
            Self::Customer(c) => c.name(),
            Self::Vendor(v) => v.name(),
        }
    }
    pub fn currency(self) -> Option<Currency<'b>> {
        match self {
            Self::Customer(c) => c.currency(),
            Self::Vendor(v) => v.currency(),
        }
    }
    pub fn is_customer(self) -> bool {
        matches!(self, Self::Customer(_))
    }
    /// Tipo de cuenta donde se publican sus documentos: A/R o A/P.
    pub fn posting_account_type(self) -> AccountType {
        match self {
            Self::Customer(_) => AccountType::Receivable,
            Self::Vendor(_) => AccountType::Payable,
        }
    }
    /// Saldo abierto en la moneda del dueño (positivo = se nos debe, para un
    /// cliente; = debemos, para un proveedor).
    pub fn balance(self) -> Numeric {
        let o = self.to_sys();
        // SAFETY: owner válido en la pila; NULL = moneda del dueño.
        let b = unsafe { sys::gncOwnerGetBalanceInCurrency(&o, std::ptr::null()) };
        // El motor da el saldo de A/P en negativo (acreedor): se normaliza.
        Numeric::from_sys(match self {
            Self::Customer(_) => b,
            // SAFETY: función pura sobre un valor.
            Self::Vendor(_) => unsafe { sys::gnc_numeric_neg(b) },
        })
    }
}

/// Datos de un cliente o proveedor nuevo.
#[derive(Debug, Clone)]
pub struct NewParty<'b> {
    /// Vacío = el siguiente número del libro (como la GUI).
    pub id: String,
    pub name: String,
    pub currency: Currency<'b>,
    pub notes: String,
    pub email: String,
}

/// Factura (cliente) o factura de proveedor (*bill*). Handle `Copy`, `!Send`.
#[derive(Clone, Copy, PartialEq)]
pub struct Invoice<'b> {
    ptr: NonNull<sys::GncInvoice>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl fmt::Debug for Invoice<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invoice({})", self.id())
    }
}

impl<'b> Invoice<'b> {
    /// # Safety
    /// `p` debe ser nulo o una factura viva del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::GncInvoice) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::GncInvoice {
        self.ptr.as_ptr()
    }
    pub fn guid(self) -> Guid {
        // SAFETY: factura viva.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn id(self) -> String {
        // SAFETY: factura viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::gncInvoiceGetID(self.raw())) }
    }
    pub fn notes(self) -> String {
        // SAFETY: factura viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::gncInvoiceGetNotes(self.raw())) }
    }
    /// `"Invoice"`, `"Bill"`, `"Credit Note"`… (sin traducir).
    pub fn type_name(self) -> String {
        // SAFETY: factura viva; cadena estática.
        unsafe { ffi::copy_str(sys::gncInvoiceGetTypeString(self.raw())) }
    }
    pub fn owner(self) -> Option<Owner<'b>> {
        // SAFETY: factura viva; el owner apunta a un dueño del mismo libro.
        unsafe { Owner::from_sys(sys::gncInvoiceGetOwner(self.raw())) }
    }
    pub fn currency(self) -> Option<Currency<'b>> {
        // SAFETY: factura viva; moneda del mismo libro.
        unsafe { currency_of(sys::gncInvoiceGetCurrency(self.raw())) }
    }
    pub fn date_opened(self) -> Option<Date> {
        // SAFETY: factura viva.
        Date::from_time64(unsafe { sys::gncInvoiceGetDateOpened(self.raw()) })
    }
    pub fn date_posted(self) -> Option<Date> {
        self.is_posted()
            // SAFETY: factura viva.
            .then(|| Date::from_time64(unsafe { sys::gncInvoiceGetDatePosted(self.raw()) }))
            .flatten()
    }
    pub fn date_due(self) -> Option<Date> {
        self.is_posted()
            // SAFETY: factura viva.
            .then(|| Date::from_time64(unsafe { sys::gncInvoiceGetDateDue(self.raw()) }))
            .flatten()
    }
    pub fn is_posted(self) -> bool {
        // SAFETY: factura viva.
        unsafe { sys::gncInvoiceIsPosted(self.raw()) != 0 }
    }
    pub fn is_paid(self) -> bool {
        // SAFETY: factura viva.
        unsafe { sys::gncInvoiceIsPaid(self.raw()) != 0 }
    }
    /// Total del documento (con impuestos), positivo.
    pub fn total(self) -> Numeric {
        // SAFETY: factura viva.
        Numeric::from_sys(unsafe { sys::gncInvoiceGetTotal(self.raw()) })
    }
    /// Saldo pendiente del lote publicado; `None` si no está publicada.
    pub fn balance_due(self) -> Option<Numeric> {
        // SAFETY: factura viva; el lote pertenece al libro.
        unsafe {
            let lot = sys::gncInvoiceGetPostedLot(self.raw());
            if lot.is_null() {
                return None;
            }
            let b = Numeric::from_sys(sys::gnc_lot_get_balance(lot));
            // El lote de un cliente tiene saldo deudor (+); el de un proveedor, acreedor (−).
            Some(if b.is_negative() {
                Numeric::from_sys(sys::gnc_numeric_neg(b.to_sys()))
            } else {
                b
            })
        }
    }
    pub fn posted_transaction(self) -> Option<Transaction<'b>> {
        // SAFETY: factura viva; transacción del mismo libro.
        unsafe { Transaction::from_raw(sys::gncInvoiceGetPostedTxn(self.raw())) }
    }
    pub fn posted_account(self) -> Option<Account<'b>> {
        // SAFETY: factura viva; cuenta del mismo libro.
        unsafe { Account::from_raw(sys::gncInvoiceGetPostedAcc(self.raw())) }
    }
    pub fn entries(self) -> Vec<Entry<'b>> {
        // SAFETY: lista interna de la factura (no se libera); se recorre de
        // inmediato sin modificarla.
        unsafe { ffi::ListIter::new(sys::gncInvoiceGetEntries(self.raw())) }
            // SAFETY: los elementos son líneas vivas de esta factura.
            .filter_map(|p| unsafe { Entry::from_raw(p.cast(), self.is_customer_doc()) })
            .collect()
    }
    /// ¿Alguna línea o impuesto va a una cuenta en otra moneda? La GUI pide
    /// entonces un tipo de cambio; sin él, `gncInvoicePostToAccount` falla
    /// dejando la publicación a medias (ADR 0005, G6).
    fn has_foreign_currencies(self) -> bool {
        // SAFETY: factura viva; la tabla devuelta es nuestra y se suelta aquí.
        unsafe {
            let t = sys::gncInvoiceGetForeignCurrencies(self.raw());
            let n = sys::g_hash_table_size(t);
            sys::g_hash_table_unref(t);
            n != 0
        }
    }
    fn is_customer_doc(self) -> bool {
        self.owner().is_some_and(Owner::is_customer)
    }
}

/// Línea de una factura (`GncEntry`).
#[derive(Clone, Copy, PartialEq)]
pub struct Entry<'b> {
    ptr: NonNull<sys::GncEntry>,
    customer: bool,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl fmt::Debug for Entry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Entry({})", self.description())
    }
}

impl<'b> Entry<'b> {
    /// # Safety
    /// `p` debe ser nulo o una línea viva del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::GncEntry, customer: bool) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            customer,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::GncEntry {
        self.ptr.as_ptr()
    }
    pub fn guid(self) -> Guid {
        // SAFETY: línea viva.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn date(self) -> Option<Date> {
        // SAFETY: línea viva; GDate por valor.
        Date::from_gdate(&unsafe { sys::gncEntryGetDateGDate(self.raw()) })
    }
    pub fn description(self) -> String {
        // SAFETY: línea viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::gncEntryGetDescription(self.raw())) }
    }
    pub fn action(self) -> String {
        // SAFETY: línea viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::gncEntryGetAction(self.raw())) }
    }
    pub fn quantity(self) -> Numeric {
        // SAFETY: línea viva.
        Numeric::from_sys(unsafe { sys::gncEntryGetQuantity(self.raw()) })
    }
    /// Precio unitario (de venta en facturas, de compra en bills).
    pub fn price(self) -> Numeric {
        // SAFETY: línea viva.
        Numeric::from_sys(unsafe {
            if self.customer {
                sys::gncEntryGetInvPrice(self.raw())
            } else {
                sys::gncEntryGetBillPrice(self.raw())
            }
        })
    }
    /// Cuenta de ingreso (facturas) o de gasto (bills).
    pub fn account(self) -> Option<Account<'b>> {
        // SAFETY: línea viva; cuenta del mismo libro.
        unsafe {
            Account::from_raw(if self.customer {
                sys::gncEntryGetInvAccount(self.raw())
            } else {
                sys::gncEntryGetBillAccount(self.raw())
            })
        }
    }
    /// Valor de la línea antes de impuestos, redondeado como en el documento.
    pub fn value(self) -> Numeric {
        // SAFETY: línea viva.
        Numeric::from_sys(unsafe {
            sys::gncEntryGetDocValue(self.raw(), 1, self.customer.into(), 0)
        })
    }
}

/// Factura nueva (sin publicar ni líneas).
#[derive(Debug, Clone)]
pub struct NewInvoice<'b> {
    /// Vacío = el siguiente número del libro.
    pub id: String,
    pub owner: Owner<'b>,
    /// `None` = la moneda del dueño.
    pub currency: Option<Currency<'b>>,
    pub date_opened: Date,
    pub notes: String,
}

/// Línea nueva de factura: `quantity × price` a `account`.
#[derive(Debug, Clone)]
pub struct NewEntry<'b> {
    pub date: Date,
    pub description: String,
    pub action: String,
    pub quantity: Numeric,
    pub price: Numeric,
    /// Normalmente ingreso (cliente) o gasto (proveedor); también activos,
    /// pasivos y tarjetas de crédito, en la moneda de la factura.
    pub account: PostableAccount<'b>,
}

/// Publicación de una factura: crea la transacción y el lote en A/R o A/P.
#[derive(Debug, Clone)]
pub struct PostInvoice<'b> {
    /// Cuenta A/R (cliente) o A/P (proveedor) en la moneda de la factura.
    pub account: PostableAccount<'b>,
    pub post_date: Date,
    pub due_date: Date,
    pub memo: String,
    /// Une las líneas de la misma cuenta en un solo split.
    pub accumulate_splits: bool,
}

/// Pago de un cliente o a un proveedor.
#[derive(Debug, Clone)]
pub struct NewPayment<'b> {
    pub owner: Owner<'b>,
    /// Cuenta A/R o A/P donde están las facturas.
    pub posted_account: PostableAccount<'b>,
    /// Banco o caja de donde sale / adonde llega el dinero.
    pub transfer_account: PostableAccount<'b>,
    /// Importe positivo en la moneda del dueño.
    pub amount: Numeric,
    pub date: Date,
    pub memo: String,
    pub num: String,
}

/// Resultado de un pago.
#[derive(Debug)]
pub struct Payment<'b> {
    pub transaction: Option<Transaction<'b>>,
    /// Saldo abierto del dueño después del pago.
    pub owner_balance: Numeric,
}

impl<'s, M: Mode> Book<'s, M> {
    pub fn customers(&self) -> Vec<Customer<'_>> {
        // SAFETY: libro vivo; los elementos son clientes del libro.
        unsafe { ffi::collection(self.raw(), ID_CUSTOMER) }
            .into_iter()
            .filter_map(|p| unsafe { Customer::from_raw(p.cast()) })
            .collect()
    }
    pub fn customer(&self, guid: Guid) -> Result<Customer<'_>> {
        // SAFETY: libro vivo; nulo o cliente del libro.
        unsafe { Customer::from_raw(lookup(self.raw(), ID_CUSTOMER, guid).cast()) }
            .ok_or_else(|| Error::not_found(format!("customer {guid} not found")))
    }
    pub fn vendors(&self) -> Vec<Vendor<'_>> {
        // SAFETY: libro vivo; los elementos son proveedores del libro.
        unsafe { ffi::collection(self.raw(), ID_VENDOR) }
            .into_iter()
            .filter_map(|p| unsafe { Vendor::from_raw(p.cast()) })
            .collect()
    }
    pub fn vendor(&self, guid: Guid) -> Result<Vendor<'_>> {
        // SAFETY: libro vivo; nulo o proveedor del libro.
        unsafe { Vendor::from_raw(lookup(self.raw(), ID_VENDOR, guid).cast()) }
            .ok_or_else(|| Error::not_found(format!("vendor {guid} not found")))
    }
    /// Cliente o proveedor con ese GUID.
    pub fn owner(&self, guid: Guid) -> Result<Owner<'_>> {
        match self.customer(guid) {
            Ok(c) => Ok(c.into()),
            Err(_) => self
                .vendor(guid)
                .map(Owner::from)
                .map_err(|_| Error::not_found(format!("customer or vendor {guid} not found"))),
        }
    }
    pub fn invoices(&self) -> Vec<Invoice<'_>> {
        // SAFETY: libro vivo; los elementos son facturas del libro.
        unsafe { ffi::collection(self.raw(), ID_INVOICE) }
            .into_iter()
            .filter_map(|p| unsafe { Invoice::from_raw(p.cast()) })
            .collect()
    }
    pub fn invoice(&self, guid: Guid) -> Result<Invoice<'_>> {
        // SAFETY: libro vivo; nulo o factura del libro.
        unsafe { Invoice::from_raw(lookup(self.raw(), ID_INVOICE, guid).cast()) }
            .ok_or_else(|| Error::not_found(format!("invoice {guid} not found")))
    }
}

fn check_party(p: &NewParty<'_>) -> Result<()> {
    if p.name.trim().is_empty() {
        return Err(Error::invalid("name is required"));
    }
    Ok(())
}

fn check_positive(field: &str, n: Numeric) -> Result<()> {
    if n.is_zero() || n.is_negative() {
        return Err(Error::invalid(format!("{field} must be > 0")));
    }
    Ok(())
}

impl<'s> Book<'s, Writable> {
    fn next_id(&self, id: &CStr) -> String {
        // SAFETY: libro vivo; devuelve memoria nueva (g_free).
        unsafe {
            ffi::GString::from_raw(sys::qof_book_increment_and_format_counter(
                self.raw(),
                id.as_ptr(),
            ))
        }
        .to_string_lossy()
    }

    fn ensure_unique_id(
        &self,
        ids: impl Iterator<Item = String>,
        kind: &str,
        id: &str,
    ) -> Result<()> {
        let mut ids = ids;
        if ids.any(|i| i == id) {
            return Err(Error::AlreadyExists(format!(
                "a {kind} with id '{id}' already exists"
            )));
        }
        Ok(())
    }

    pub fn create_customer<'b>(&'b self, spec: NewParty<'b>) -> Result<Customer<'b>> {
        self.require_writable()?;
        check_party(&spec)?;
        if !spec.id.is_empty() {
            self.ensure_unique_id(
                self.customers().into_iter().map(Customer::id),
                "customer",
                &spec.id,
            )?;
        }
        let (name, notes, email) = (
            ffi::cstring("name", &spec.name)?,
            ffi::cstring("notes", &spec.notes)?,
            ffi::cstring("email", &spec.email)?,
        );
        let id = ffi::cstring("id", &spec.id)?;
        self.before_change()?;
        let id = if spec.id.is_empty() {
            ffi::cstring("id", &self.next_id(ID_CUSTOMER))?
        } else {
            id
        };
        // SAFETY: libro escribible; el cliente se crea y confirma en un solo bloque.
        unsafe {
            let c = sys::gncCustomerCreate(self.raw());
            sys::gncCustomerBeginEdit(c);
            sys::gncCustomerSetID(c, id.as_ptr());
            sys::gncCustomerSetName(c, name.as_ptr());
            sys::gncCustomerSetNotes(c, notes.as_ptr());
            sys::gncCustomerSetCurrency(c, spec.currency.commodity().raw());
            let a = sys::gncCustomerGetAddr(c);
            sys::gncAddressBeginEdit(a);
            sys::gncAddressSetName(a, name.as_ptr());
            sys::gncAddressSetEmail(a, email.as_ptr());
            sys::gncAddressCommitEdit(a);
            sys::gncCustomerCommitEdit(c);
            Customer::from_raw(c)
                .ok_or_else(|| Error::Unavailable("gncCustomerCreate failed".into()))
        }
    }

    pub fn create_vendor<'b>(&'b self, spec: NewParty<'b>) -> Result<Vendor<'b>> {
        self.require_writable()?;
        check_party(&spec)?;
        if !spec.id.is_empty() {
            self.ensure_unique_id(
                self.vendors().into_iter().map(Vendor::id),
                "vendor",
                &spec.id,
            )?;
        }
        let (name, notes, email) = (
            ffi::cstring("name", &spec.name)?,
            ffi::cstring("notes", &spec.notes)?,
            ffi::cstring("email", &spec.email)?,
        );
        ffi::cstring("id", &spec.id)?;
        self.before_change()?;
        let id = if spec.id.is_empty() {
            self.next_id(ID_VENDOR)
        } else {
            spec.id
        };
        let id = ffi::cstring("id", &id)?;
        // SAFETY: libro escribible; el proveedor se crea y confirma en un solo bloque.
        unsafe {
            let v = sys::gncVendorCreate(self.raw());
            sys::gncVendorBeginEdit(v);
            sys::gncVendorSetID(v, id.as_ptr());
            sys::gncVendorSetName(v, name.as_ptr());
            sys::gncVendorSetNotes(v, notes.as_ptr());
            sys::gncVendorSetCurrency(v, spec.currency.commodity().raw());
            let a = sys::gncVendorGetAddr(v);
            sys::gncAddressBeginEdit(a);
            sys::gncAddressSetName(a, name.as_ptr());
            sys::gncAddressSetEmail(a, email.as_ptr());
            sys::gncAddressCommitEdit(a);
            sys::gncVendorCommitEdit(v);
            Vendor::from_raw(v).ok_or_else(|| Error::Unavailable("gncVendorCreate failed".into()))
        }
    }

    /// Crea una factura vacía y sin publicar. La moneda debe ser la del dueño.
    pub fn create_invoice<'b>(&'b self, spec: NewInvoice<'b>) -> Result<Invoice<'b>> {
        self.require_writable()?;
        let owner_cur = spec
            .owner
            .currency()
            .ok_or_else(|| Error::precondition("owner has no currency"))?;
        let currency = spec.currency.unwrap_or(owner_cur);
        if currency != owner_cur {
            return Err(Error::invalid(format!(
                "invoice currency {} must match the owner's currency {}",
                currency.iso_code(),
                owner_cur.iso_code()
            )));
        }
        if !spec.id.is_empty() {
            self.ensure_unique_id(
                self.invoices().into_iter().map(Invoice::id),
                "invoice",
                &spec.id,
            )?;
        }
        ffi::cstring("id", &spec.id)?;
        let notes = ffi::cstring("notes", &spec.notes)?;
        self.before_change()?;
        let id = if spec.id.is_empty() {
            self.next_id(ID_INVOICE)
        } else {
            spec.id
        };
        let id = ffi::cstring("id", &id)?;
        let mut owner = spec.owner.to_sys();
        // SAFETY: libro escribible; factura nueva confirmada en un solo bloque.
        // gncInvoiceSetOwner copia el owner.
        unsafe {
            let inv = sys::gncInvoiceCreate(self.raw());
            sys::gncInvoiceBeginEdit(inv);
            sys::gncInvoiceSetID(inv, id.as_ptr());
            sys::gncInvoiceSetOwner(inv, &mut owner);
            sys::gncInvoiceSetCurrency(inv, currency.commodity().raw());
            sys::gncInvoiceSetDateOpened(inv, spec.date_opened.to_time64_neutral());
            sys::gncInvoiceSetNotes(inv, notes.as_ptr());
            sys::gncInvoiceCommitEdit(inv);
            Invoice::from_raw(inv)
                .ok_or_else(|| Error::Unavailable("gncInvoiceCreate failed".into()))
        }
    }

    /// Agrega una línea a una factura sin publicar.
    pub fn add_invoice_entry<'b>(
        &'b self,
        invoice: Invoice<'b>,
        e: NewEntry<'b>,
    ) -> Result<Entry<'b>> {
        self.require_writable()?;
        if invoice.is_posted() {
            return Err(Error::precondition(format!(
                "invoice {} is already posted",
                invoice.id()
            )));
        }
        check_positive("quantity", e.quantity)?;
        if e.price.is_negative() {
            return Err(Error::invalid("price must be >= 0"));
        }
        let customer = invoice.is_customer_doc();
        let acc = e.account.account();
        check_entry_account(invoice, acc)?;
        let desc = ffi::cstring("description", &e.description)?;
        let action = ffi::cstring("action", &e.action)?;
        self.before_change()?;
        // SAFETY: libro escribible; línea nueva editada y unida a la factura en
        // un solo bloque. Sin tabla de impuestos: la línea no tributa.
        unsafe {
            let en = sys::gncEntryCreate(self.raw());
            sys::gncEntryBeginEdit(en);
            sys::gncEntrySetDate(en, e.date.to_time64_neutral());
            sys::gncEntrySetDateEntered(en, sys::gnc_time(std::ptr::null_mut()));
            sys::gncEntrySetDescription(en, desc.as_ptr());
            sys::gncEntrySetAction(en, action.as_ptr());
            sys::gncEntrySetQuantity(en, e.quantity.to_sys());
            if customer {
                sys::gncEntrySetInvAccount(en, acc.raw());
                sys::gncEntrySetInvPrice(en, e.price.to_sys());
                sys::gncEntrySetInvTaxable(en, 0);
            } else {
                sys::gncEntrySetBillAccount(en, acc.raw());
                sys::gncEntrySetBillPrice(en, e.price.to_sys());
                sys::gncEntrySetBillTaxable(en, 0);
            }
            sys::gncEntryCommitEdit(en);
            sys::gncInvoiceBeginEdit(invoice.raw());
            if customer {
                sys::gncInvoiceAddEntry(invoice.raw(), en);
            } else {
                sys::gncBillAddEntry(invoice.raw(), en);
            }
            sys::gncInvoiceCommitEdit(invoice.raw());
            Entry::from_raw(en, customer)
                .ok_or_else(|| Error::Unavailable("gncEntryCreate failed".into()))
        }
    }

    /// Publica la factura con `gncInvoicePostToAccount`: crea la transacción
    /// en A/R o A/P y el lote que luego cierran los pagos.
    pub fn post_invoice<'b>(
        &'b self,
        invoice: Invoice<'b>,
        p: PostInvoice<'b>,
    ) -> Result<Transaction<'b>> {
        self.require_writable()?;
        self.require_postable_date(p.post_date)?;
        if invoice.is_posted() {
            return Err(Error::precondition(format!(
                "invoice {} is already posted",
                invoice.id()
            )));
        }
        if invoice.entries().is_empty() {
            return Err(Error::precondition(
                "cannot post an invoice without entries",
            ));
        }
        if invoice.has_foreign_currencies() {
            return Err(Error::precondition(
                "the invoice has entries in accounts with another currency and needs an \
                 exchange rate: post it from GnuCash",
            ));
        }
        if p.due_date < p.post_date {
            return Err(Error::invalid("due_date must not be before post_date"));
        }
        let owner = invoice
            .owner()
            .ok_or_else(|| Error::precondition("invoice has no customer or vendor"))?;
        let acc = p.account.account();
        check_posting_account(owner, acc, invoice.currency())?;
        let memo = ffi::cstring("memo", &p.memo)?;
        self.before_change()?;
        // SAFETY: factura viva sin publicar; cuenta del libro; autopay
        // desactivado: los pagos se aplican explícitamente.
        let tx = unsafe {
            sys::gncInvoicePostToAccount(
                invoice.raw(),
                acc.raw(),
                p.post_date.to_time64_neutral(),
                p.due_date.to_time64_neutral(),
                memo.as_ptr(),
                p.accumulate_splits.into(),
                0,
            )
        };
        // SAFETY: nulo o transacción del libro.
        unsafe { Transaction::from_raw(tx) }.ok_or_else(|| {
            Error::precondition("gncInvoicePostToAccount refused to post the invoice")
        })
    }

    /// Aplica un pago con `gncOwnerApplyPaymentSecs`: crea la transacción
    /// banco ↔ A/R o A/P y la asigna a las facturas abiertas más antiguas.
    pub fn apply_payment<'b>(&'b self, p: NewPayment<'b>) -> Result<Payment<'b>> {
        self.require_writable()?;
        self.require_postable_date(p.date)?;
        check_positive("amount", p.amount)?;
        let posted = p.posted_account.account();
        let xfer = p.transfer_account.account();
        check_posting_account(p.owner, posted, p.owner.currency())?;
        // El motor redondearía el importe en silencio al crear los splits.
        let commodity = posted
            .commodity()
            .ok_or_else(|| Error::precondition("posted account has no commodity"))?;
        let amount = Money::new(p.amount, commodity)
            .map_err(|e| e.context("amount"))?
            .value();
        if posted == xfer {
            return Err(Error::invalid(
                "transfer account must differ from the posted account",
            ));
        }
        if matches!(
            xfer.account_type(),
            Some(AccountType::Receivable | AccountType::Payable)
        ) {
            return Err(Error::invalid("transfer account cannot be A/R or A/P"));
        }
        if xfer.commodity() != posted.commodity() {
            return Err(Error::invalid(
                "transfer account must be in the same currency as the posted account",
            ));
        }
        for a in [posted, xfer] {
            a.exact_amount(amount).map_err(|e| e.context("amount"))?;
        }
        let memo = ffi::cstring("memo", &p.memo)?;
        let num = ffi::cstring("num", &p.num)?;
        let owner = p.owner.to_sys();
        let mut tx: *mut sys::Transaction = std::ptr::null_mut();
        let exch = Numeric::new(1, 1)?;
        self.before_change()?;
        // SAFETY: owner válido en la pila; cuentas del libro; lots = NULL
        // (todos los lotes abiertos del dueño); auto_pay aplica el pago.
        unsafe {
            sys::gncOwnerApplyPaymentSecs(
                &owner,
                &mut tx,
                std::ptr::null_mut(),
                posted.raw(),
                xfer.raw(),
                amount.to_sys(),
                exch.to_sys(),
                p.date.to_time64_neutral(),
                memo.as_ptr(),
                num.as_ptr(),
                1,
            );
        }
        Ok(Payment {
            // SAFETY: nulo o transacción del libro creada por el motor.
            transaction: unsafe { Transaction::from_raw(tx) },
            owner_balance: p.owner.balance(),
        })
    }
}

/// Cuentas que la GUI ofrece para una línea (ADR 0005, G5 y G6): ni A/R, A/P,
/// banco, efectivo, patrimonio o trading; ni gastos en una factura de cliente,
/// ni ingresos en una de proveedor. Y en la moneda de la factura.
fn check_entry_account(invoice: Invoice<'_>, acc: Account<'_>) -> Result<()> {
    use AccountType::*;
    let wrong_side = if invoice.is_customer_doc() {
        Expense
    } else {
        Income
    };
    let ty = acc
        .account_type()
        .ok_or_else(|| Error::precondition("account has an unknown type"))?;
    if ty == wrong_side
        || matches!(
            ty,
            Receivable | Payable | Bank | Cash | Equity | Trading | Root
        )
    {
        return Err(Error::invalid(format!(
            "account '{}' of type {} cannot be used in this invoice's entries",
            acc.full_name(),
            ty.as_str()
        )));
    }
    let currency = invoice
        .currency()
        .ok_or_else(|| Error::precondition("invoice has no currency"))?;
    if acc.commodity() != Some(currency.commodity()) {
        return Err(Error::invalid(format!(
            "account '{}' must be in {}, the invoice currency",
            acc.full_name(),
            currency.iso_code()
        )));
    }
    Ok(())
}

fn check_posting_account(
    owner: Owner<'_>,
    acc: Account<'_>,
    currency: Option<Currency<'_>>,
) -> Result<()> {
    let want = owner.posting_account_type();
    if acc.account_type() != Some(want) {
        return Err(Error::invalid(format!(
            "account '{}' must be of type {}",
            acc.full_name(),
            want.as_str()
        )));
    }
    if let Some(c) = currency {
        if acc.commodity() != Some(c.commodity()) {
            return Err(Error::invalid(format!(
                "account '{}' must be in {}",
                acc.full_name(),
                c.iso_code()
            )));
        }
    }
    Ok(())
}
