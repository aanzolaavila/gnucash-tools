use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::{Account, PostableAccount};
use crate::book::{Book, Writable};
use crate::commodity::{Currency, Money};
use crate::error::{Error, Result};
use crate::ffi::{self, ListIter};
use crate::types::{Date, Guid, Numeric};

// ---------------------------------------------------------------- lectura

/// Transacción del libro. Handle `Copy`, `!Send`, atado al préstamo del libro.
#[derive(Clone, Copy)]
pub struct Transaction<'b> {
    ptr: NonNull<sys::Transaction>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Transaction<'b> {
    /// # Safety
    /// `p` debe ser nulo o una transacción viva del libro prestado por `'b`.
    pub(crate) unsafe fn from_raw(p: *mut sys::Transaction) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    pub(crate) fn raw(self) -> *mut sys::Transaction {
        self.ptr.as_ptr()
    }

    pub fn guid(self) -> Guid {
        // SAFETY: transacción viva.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn post_date(self) -> Option<Date> {
        // SAFETY: transacción viva; devuelve un GDate por valor.
        Date::from_gdate(&unsafe { sys::xaccTransGetDatePostedGDate(self.raw()) })
    }
    pub fn currency(self) -> Option<Currency<'b>> {
        // SAFETY: transacción viva; su moneda es del mismo libro.
        let c = unsafe {
            crate::commodity::Commodity::from_raw(sys::xaccTransGetCurrency(self.raw()))
        }?;
        Currency::try_from(c).ok()
    }
    pub fn num(self) -> String {
        // SAFETY: transacción viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccTransGetNum(self.raw())) }
    }
    pub fn description(self) -> String {
        // SAFETY: transacción viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccTransGetDescription(self.raw())) }
    }
    pub fn notes(self) -> String {
        // SAFETY: transacción viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccTransGetNotes(self.raw())) }
    }
    pub fn splits(self) -> Vec<Split<'b>> {
        // SAFETY: lista interna de la transacción (no se libera); se recorre
        // de inmediato sin modificar la transacción.
        unsafe { ListIter::new(sys::xaccTransGetSplitList(self.raw())) }
            // SAFETY: los elementos son splits de esta transacción.
            .filter_map(|p| unsafe { Split::from_raw(p.cast()) })
            .collect()
    }
    /// Motivo por el que la transacción es de solo lectura (p. ej. generada
    /// por una factura), si lo hay.
    pub fn read_only_reason(self) -> Option<String> {
        // SAFETY: transacción viva.
        let p = unsafe { sys::xaccTransGetReadOnly(self.raw()) };
        // SAFETY: nulo o cadena del motor.
        (!p.is_null()).then(|| unsafe { ffi::copy_str(p) })
    }
    pub fn has_reconciled_splits(self) -> bool {
        // SAFETY: transacción viva.
        unsafe { sys::xaccTransHasReconciledSplits(self.raw()) != 0 }
    }
    pub fn is_read_only_by_posted_date(self) -> bool {
        // SAFETY: transacción viva.
        unsafe { sys::xaccTransIsReadonlyByPostedDate(self.raw()) != 0 }
    }

    /// Falla si la transacción no admite cambios: marcada de solo lectura (p.
    /// ej. generada por una factura) o anterior al umbral del libro.
    pub(crate) fn require_editable(self) -> Result<()> {
        if let Some(why) = self.read_only_reason() {
            return Err(Error::precondition(format!(
                "transaction is read-only: {why}"
            )));
        }
        if self.is_read_only_by_posted_date() {
            return Err(Error::precondition(
                "transaction is before the book's auto-read-only threshold",
            ));
        }
        Ok(())
    }

    /// Clave de idempotencia con la que se creó, si la tiene (slot KVP
    /// `gnucash-api/idempotency-key`).
    pub fn idempotency_key(self) -> Option<String> {
        let mut v = ffi::GValue::empty();
        // SAFETY: transacción viva; ruta de 2 componentes con cadenas válidas;
        // el motor solo inicializa `v` si el slot existe.
        unsafe {
            sys::qof_instance_get_kvp(
                self.raw().cast(),
                v.as_mut_ptr(),
                2,
                KVP_NS.as_ptr(),
                KVP_IDEMPOTENCY_KEY.as_ptr(),
            )
        };
        v.get_string().filter(|k| !k.is_empty())
    }
}

/// Espacio de nombres de los slots KVP que escribe este proyecto.
const KVP_NS: &CStr = c"gnucash-api";
const KVP_IDEMPOTENCY_KEY: &CStr = c"idempotency-key";
/// Longitud máxima de una clave de idempotencia, en bytes.
pub const MAX_IDEMPOTENCY_KEY_LEN: usize = 255;

impl fmt::Debug for Transaction<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Transaction({})", self.guid())
    }
}

/// Estado de conciliación de un split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileState {
    New,
    Cleared,
    Reconciled,
    Frozen,
    Void,
    Unknown(u8),
}

impl ReconcileState {
    fn from_char(c: u8) -> Self {
        match c {
            b'n' => Self::New,
            b'c' => Self::Cleared,
            b'y' => Self::Reconciled,
            b'f' => Self::Frozen,
            b'v' => Self::Void,
            other => Self::Unknown(other),
        }
    }
    /// Carácter que usa GnuCash ("n", "c", "y", "f", "v").
    pub fn as_char(self) -> char {
        match self {
            Self::New => 'n',
            Self::Cleared => 'c',
            Self::Reconciled => 'y',
            Self::Frozen => 'f',
            Self::Void => 'v',
            Self::Unknown(c) => c as char,
        }
    }
}

impl std::str::FromStr for ReconcileState {
    type Err = Error;
    /// Acepta los caracteres de GnuCash: "n", "c", "y", "f" o "v".
    fn from_str(s: &str) -> Result<Self> {
        match s.as_bytes() {
            [c @ (b'n' | b'c' | b'y' | b'f' | b'v')] => Ok(Self::from_char(*c)),
            _ => Err(Error::invalid(format!(
                "invalid reconcile state '{s}': expected n, c, y, f or v"
            ))),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Split<'b> {
    ptr: NonNull<sys::Split>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Split<'b> {
    /// # Safety
    /// `p` debe ser nulo o un split vivo del libro prestado por `'b`.
    pub(crate) unsafe fn from_raw(p: *mut sys::Split) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    pub(crate) fn raw(self) -> *mut sys::Split {
        self.ptr.as_ptr()
    }
    pub fn guid(self) -> Guid {
        // SAFETY: split vivo.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn account(self) -> Option<Account<'b>> {
        // SAFETY: split vivo; su cuenta es del mismo libro.
        unsafe { Account::from_raw(sys::xaccSplitGetAccount(self.raw())) }
    }
    /// Valor en la moneda de la transacción.
    pub fn value(self) -> Numeric {
        // SAFETY: split vivo.
        Numeric::from_sys(unsafe { sys::xaccSplitGetValue(self.raw()) })
    }
    /// Cantidad en el commodity de la cuenta.
    pub fn amount(self) -> Numeric {
        // SAFETY: split vivo.
        Numeric::from_sys(unsafe { sys::xaccSplitGetAmount(self.raw()) })
    }
    pub fn memo(self) -> String {
        // SAFETY: split vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccSplitGetMemo(self.raw())) }
    }
    pub fn action(self) -> String {
        // SAFETY: split vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccSplitGetAction(self.raw())) }
    }
    pub fn reconcile_state(self) -> ReconcileState {
        // SAFETY: split vivo.
        ReconcileState::from_char(unsafe { sys::xaccSplitGetReconcile(self.raw()) } as u8)
    }
    /// Transacción a la que pertenece.
    pub fn transaction(self) -> Transaction<'b> {
        // SAFETY: split vivo; todo split tiene transacción padre del mismo libro.
        unsafe { Transaction::from_raw(sys::xaccSplitGetParent(self.raw())) }
            .expect("split without parent transaction")
    }
    /// Saldo de la cuenta inmediatamente después de este split (el "saldo
    /// corrido" del registro de GnuCash), en el commodity de la cuenta.
    pub fn running_balance(self) -> Numeric {
        // SAFETY: split vivo.
        Numeric::from_sys(unsafe { sys::xaccSplitGetBalance(self.raw()) })
    }
    /// El otro split si la transacción tiene exactamente dos.
    pub fn other_split(self) -> Option<Split<'b>> {
        // SAFETY: split vivo; devuelve nulo o un split de la misma transacción.
        unsafe { Split::from_raw(sys::xaccSplitGetOtherSplit(self.raw())) }
    }
    /// Fecha de conciliación, si el split está conciliado.
    pub fn date_reconciled(self) -> Option<Date> {
        if self.reconcile_state() != ReconcileState::Reconciled {
            return None;
        }
        // SAFETY: split vivo.
        Date::from_time64(unsafe { sys::xaccSplitGetDateReconciled(self.raw()) })
    }
}

impl fmt::Debug for Split<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Split({})", self.guid())
    }
}

// ---------------------------------------------------------------- escritura

/// Estado del builder: aún no se verificó que la transacción cuadre.
#[derive(Debug)]
pub enum Unbalanced {}
/// Estado del builder: la suma de valores es exactamente cero.
#[derive(Debug)]
pub enum Balanced {}

/// Un split ya validado contra la moneda de la transacción y el commodity de
/// su cuenta.
#[derive(Debug, Clone)]
struct SplitSpec<'b> {
    account: PostableAccount<'b>,
    value: Money<'b>,
    /// En el commodity de la cuenta y con su fracción.
    amount: Numeric,
    memo: String,
    action: String,
}

/// Datos de un split nuevo.
#[derive(Debug, Clone)]
pub struct SplitInput<'b> {
    pub account: PostableAccount<'b>,
    /// Valor en la moneda de la transacción.
    pub value: Numeric,
    /// Cantidad en el commodity de la cuenta. Obligatoria si ese commodity no
    /// es la moneda de la transacción.
    pub amount: Option<Numeric>,
    pub memo: String,
    pub action: String,
}

/// Builder de transacciones con typestate: solo `TxBuilder<Balanced>` se puede
/// confirmar, y solo se llega a él con [`TxBuilder::balance`].
#[derive(Debug, Clone)]
pub struct TxBuilder<'b, S = Unbalanced> {
    currency: Currency<'b>,
    post_date: Date,
    num: String,
    description: String,
    notes: String,
    idempotency_key: Option<String>,
    splits: Vec<SplitSpec<'b>>,
    _state: PhantomData<S>,
}

impl<'b> TxBuilder<'b, Unbalanced> {
    pub fn new(currency: Currency<'b>, post_date: Date) -> Self {
        Self {
            currency,
            post_date,
            num: String::new(),
            description: String::new(),
            notes: String::new(),
            idempotency_key: None,
            splits: Vec::new(),
            _state: PhantomData,
        }
    }
    /// Clave de idempotencia: confirmar dos veces con la misma clave devuelve
    /// la transacción existente en vez de duplicarla. Vacía = sin clave.
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        let key = key.into();
        self.idempotency_key = (!key.is_empty()).then_some(key);
        self
    }
    pub fn num(mut self, num: impl Into<String>) -> Self {
        self.num = num.into();
        self
    }
    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = d.into();
        self
    }
    pub fn notes(mut self, n: impl Into<String>) -> Self {
        self.notes = n.into();
        self
    }

    /// Agrega un split validando moneda, precisión y signos.
    pub fn split(mut self, input: SplitInput<'b>) -> Result<Self> {
        let at = format!("splits[{}]", self.splits.len());
        let cur = self.currency.commodity();
        let value = Money::new(input.value, cur).map_err(|e| prefix(&at, "value", e))?;
        let acc_comm = input
            .account
            .account()
            .commodity()
            .ok_or_else(|| Error::precondition(format!("{at}: account has no commodity")))?;
        let amount = if acc_comm == cur {
            if let Some(a) = input.amount {
                let a = Money::new(a, cur).map_err(|e| prefix(&at, "amount", e))?;
                if a != value {
                    return Err(Error::invalid(format!(
                        "{at}: amount must equal value when the account uses the transaction currency"
                    )));
                }
            }
            value.value()
        } else {
            let a = input.amount.ok_or_else(|| {
                Error::invalid(format!(
                    "{at}.amount is required: account commodity {} differs from {}",
                    acc_comm.mnemonic(),
                    self.currency.iso_code()
                ))
            })?;
            let (v, n) = (value.value(), a);
            if v.is_zero() != n.is_zero() || v.is_negative() != n.is_negative() {
                return Err(Error::invalid(format!(
                    "{at}: amount and value must have the same sign"
                )));
            }
            a
        };
        let amount = input
            .account
            .account()
            .exact_amount(amount)
            .map_err(|e| prefix(&at, "amount", e))?;
        self.splits.push(SplitSpec {
            account: input.account,
            value,
            amount,
            memo: input.memo,
            action: input.action,
        });
        Ok(self)
    }

    /// Verifica que haya al menos dos splits y que la suma de valores sea
    /// exactamente cero. Es la única forma de obtener un `TxBuilder<Balanced>`.
    pub fn balance(self) -> Result<TxBuilder<'b, Balanced>> {
        if self.splits.len() < 2 {
            return Err(Error::invalid("a transaction needs at least 2 splits"));
        }
        // Todos los valores tienen el mismo denominador (fracción de la moneda).
        let total: i128 = self
            .splits
            .iter()
            .map(|s| i128::from(s.value.value().num()))
            .sum();
        if total != 0 {
            return Err(Error::invalid(format!(
                "transaction is unbalanced by {total}/{} {} (sum of split values must be 0)",
                self.currency.commodity().fraction(),
                self.currency.iso_code()
            )));
        }
        let Self {
            currency,
            post_date,
            num,
            description,
            notes,
            idempotency_key,
            splits,
            ..
        } = self;
        Ok(TxBuilder {
            currency,
            post_date,
            num,
            description,
            notes,
            idempotency_key,
            splits,
            _state: PhantomData,
        })
    }
}

fn prefix(at: &str, field: &str, e: Error) -> Error {
    match e {
        Error::InvalidArgument(m) => Error::invalid(format!("{at}.{field}: {m}")),
        other => other,
    }
}

/// Guarda de edición de una transacción nueva: si no se confirma, el `Drop`
/// la destruye para que nunca quede a medio escribir en el libro.
struct NewTransactionEdit {
    trans: *mut sys::Transaction,
    committed: bool,
}

impl NewTransactionEdit {
    /// # Safety
    /// `book` debe ser un libro escribible y vivo en este hilo.
    unsafe fn begin(book: *mut sys::QofBook) -> Self {
        // SAFETY: garantizado por el contrato.
        let trans = unsafe { sys::xaccMallocTransaction(book) };
        // SAFETY: transacción recién creada.
        unsafe { sys::xaccTransBeginEdit(trans) };
        Self {
            trans,
            committed: false,
        }
    }
    fn commit(mut self) -> *mut sys::Transaction {
        // SAFETY: la edición sigue abierta.
        unsafe { sys::xaccTransCommitEdit(self.trans) };
        self.committed = true;
        self.trans
    }
}

impl Drop for NewTransactionEdit {
    fn drop(&mut self) {
        if !self.committed {
            // SAFETY: edición abierta; destruir + confirmar la descarta.
            unsafe {
                sys::xaccTransDestroy(self.trans);
                sys::xaccTransCommitEdit(self.trans);
            }
        }
    }
}

/// Resultado de confirmar una transacción.
#[derive(Debug, Clone, Copy)]
pub struct Committed<'b> {
    pub transaction: Transaction<'b>,
    /// `true` si la clave de idempotencia ya existía y no se creó nada.
    pub replayed: bool,
}

/// Transacción validada y con todas sus cadenas C listas: aplicarla ya no
/// puede fallar por datos de entrada.
struct Prepared<'b> {
    tx: TxBuilder<'b, Balanced>,
    num: CString,
    description: CString,
    notes: CString,
    key: Option<CString>,
    texts: Vec<(CString, CString)>,
    existing: Option<Transaction<'b>>,
}

/// Fracción reducida, para comparar valores con distinto denominador.
fn reduced(n: Numeric) -> (i64, i64) {
    fn gcd(a: i64, b: i64) -> i64 {
        if b == 0 {
            a.abs().max(1)
        } else {
            gcd(b, a % b)
        }
    }
    let g = gcd(n.num(), n.denom());
    (n.num() / g, n.denom() / g)
}

/// ¿La transacción existente es la misma que la pedida? (fecha, moneda y
/// splits como multiconjunto de cuenta + valor).
fn same_transaction(existing: Transaction<'_>, tx: &TxBuilder<'_, Balanced>) -> bool {
    let mut a: Vec<(String, (i64, i64))> = existing
        .splits()
        .into_iter()
        .map(|s| {
            (
                s.account()
                    .map(|a| a.guid().to_string())
                    .unwrap_or_default(),
                reduced(s.value()),
            )
        })
        .collect();
    let mut b: Vec<(String, (i64, i64))> = tx
        .splits
        .iter()
        .map(|s| {
            (
                s.account.account().guid().to_string(),
                reduced(s.value.value()),
            )
        })
        .collect();
    a.sort();
    b.sort();
    existing.post_date() == Some(tx.post_date)
        && existing.currency().map(|c| c.commodity()) == Some(tx.currency.commodity())
        && a == b
}

impl<'s> Book<'s, Writable> {
    /// Busca la transacción creada con esa clave de idempotencia. Recorre las
    /// transacciones del libro: O(n).
    pub fn transaction_by_idempotency_key(&self, key: &str) -> Option<Transaction<'_>> {
        // SAFETY: libro vivo; la colección no cambia durante el recorrido.
        unsafe { ffi::collection(self.raw(), c"Trans") }
            .into_iter()
            // SAFETY: instancias de la colección de transacciones del libro.
            .filter_map(|p| unsafe { Transaction::from_raw(p.cast()) })
            .find(|t| t.idempotency_key().as_deref() == Some(key))
    }

    fn prepare<'b>(&'b self, tx: TxBuilder<'b, Balanced>) -> Result<Prepared<'b>> {
        self.require_postable_date(tx.post_date)?;
        let key = match &tx.idempotency_key {
            Some(k) if k.len() > MAX_IDEMPOTENCY_KEY_LEN => {
                return Err(Error::invalid(format!(
                    "idempotency_key: longer than {MAX_IDEMPOTENCY_KEY_LEN} bytes"
                )));
            }
            Some(k) => Some(ffi::cstring("idempotency_key", k)?),
            None => None,
        };
        let existing = match &tx.idempotency_key {
            Some(k) => self.transaction_by_idempotency_key(k),
            None => None,
        };
        if let Some(e) = existing {
            if !same_transaction(e, &tx) {
                return Err(Error::precondition(format!(
                    "idempotency_key: already used by transaction {} with different date, currency or splits",
                    e.guid()
                )));
            }
        }
        // Todo lo que puede fallar ocurre antes de tocar el motor.
        let texts = tx
            .splits
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Ok((
                    ffi::cstring(&format!("splits[{i}].memo"), &s.memo)?,
                    ffi::cstring(&format!("splits[{i}].action"), &s.action)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Prepared {
            num: ffi::cstring("num", &tx.num)?,
            description: ffi::cstring("description", &tx.description)?,
            notes: ffi::cstring("notes", &tx.notes)?,
            key,
            texts,
            existing,
            tx,
        })
    }

    fn apply<'b>(&'b self, p: Prepared<'b>) -> Result<Committed<'b>> {
        if let Some(t) = p.existing {
            return Ok(Committed {
                transaction: t,
                replayed: true,
            });
        }
        self.before_change()?;
        let tx = &p.tx;
        // SAFETY: libro escribible y vivo en este hilo.
        let edit = unsafe { NewTransactionEdit::begin(self.raw()) };
        let t = edit.trans;
        // SAFETY: edición abierta sobre `t`; cuentas y commodities son del libro.
        unsafe {
            sys::xaccTransSetCurrency(t, tx.currency.commodity().raw());
            sys::xaccTransSetDatePostedGDate(t, tx.post_date.to_gdate());
            sys::xaccTransSetDateEnteredSecs(t, sys::gnc_time(std::ptr::null_mut()));
            sys::xaccTransSetNum(t, p.num.as_ptr());
            sys::xaccTransSetDescription(t, p.description.as_ptr());
            if !tx.notes.is_empty() {
                sys::xaccTransSetNotes(t, p.notes.as_ptr());
            }
            if let Some(key) = &p.key {
                let v = ffi::GValue::string(key);
                sys::qof_instance_set_kvp(
                    t.cast(),
                    v.as_ptr(),
                    2,
                    KVP_NS.as_ptr(),
                    KVP_IDEMPOTENCY_KEY.as_ptr(),
                );
            }
            for (s, (memo, action)) in tx.splits.iter().zip(&p.texts) {
                let sp = sys::xaccMallocSplit(self.raw());
                sys::xaccSplitSetParent(sp, t);
                // La cuenta va antes del amount: el motor usa su fracción.
                sys::xaccSplitSetAccount(sp, s.account.account().raw());
                sys::xaccSplitSetValue(sp, s.value.value().to_sys());
                sys::xaccSplitSetAmount(sp, s.amount.to_sys());
                sys::xaccSplitSetMemo(sp, memo.as_ptr());
                if !s.action.is_empty() {
                    sys::xaccSplitSetAction(sp, action.as_ptr());
                }
            }
        }
        let t = edit.commit();
        // SAFETY: transacción recién confirmada en este libro.
        let transaction = unsafe { Transaction::from_raw(t) }
            .ok_or_else(|| Error::Unavailable("xaccMallocTransaction failed".into()))?;
        Ok(Committed {
            transaction,
            replayed: false,
        })
    }

    /// Confirma una transacción cuadrada en un único ciclo de edición. Con
    /// clave de idempotencia ya usada devuelve la existente (`replayed`), o
    /// falla si aquella era distinta.
    pub fn commit_transaction<'b>(&'b self, tx: TxBuilder<'b, Balanced>) -> Result<Committed<'b>> {
        self.require_writable()?;
        let p = self.prepare(tx)?;
        self.apply(p)
    }

    /// Confirma un lote de forma atómica: o se crean todas o ninguna.
    ///
    /// 1. Se validan todas antes de escribir nada (fechas, cadenas, claves de
    ///    idempotencia, claves repetidas dentro del lote).
    /// 2. Se confirman en orden, revisando el backend tras cada una. Si el
    ///    backend falla, se destruyen las ya creadas del lote, en orden inverso.
    ///
    /// Si el proceso muere a mitad, en SQL el lote puede quedar incompleto:
    /// reintentarlo con claves de idempotencia lo completa (ADR 0001).
    pub fn commit_batch<'b>(
        &'b self,
        txs: Vec<TxBuilder<'b, Balanced>>,
    ) -> Result<Vec<Committed<'b>>> {
        self.require_writable()?;
        if txs.is_empty() {
            return Err(Error::invalid("transactions: the batch is empty"));
        }
        let mut keys = HashSet::new();
        for (i, tx) in txs.iter().enumerate() {
            if let Some(k) = &tx.idempotency_key {
                if !keys.insert(k.clone()) {
                    return Err(Error::invalid(format!(
                        "transactions[{i}]: idempotency_key repeated within the batch"
                    )));
                }
            }
        }
        let prepared = txs
            .into_iter()
            .enumerate()
            .map(|(i, tx)| {
                self.prepare(tx)
                    .map_err(|e| e.context(&format!("transactions[{i}]")))
            })
            .collect::<Result<Vec<_>>>()?;

        let mut done: Vec<Committed<'b>> = Vec::with_capacity(prepared.len());
        for (i, p) in prepared.into_iter().enumerate() {
            let r = self.apply(p).and_then(|c| {
                self.take_backend_error("committing transaction")
                    .map(|()| c)
            });
            match r {
                Ok(c) => done.push(c),
                Err(e) => {
                    for c in done.iter().rev().filter(|c| !c.replayed) {
                        let raw = c.transaction.raw();
                        // SAFETY: transacción creada por este lote; ningún
                        // handle suyo sale de esta función si falla.
                        unsafe {
                            sys::xaccTransBeginEdit(raw);
                            sys::xaccTransDestroy(raw);
                            sys::xaccTransCommitEdit(raw);
                        }
                    }
                    tracing::warn!(index = i, error = %e, "batch rolled back");
                    return Err(e.context(&format!("transactions[{i}]")));
                }
            }
        }
        Ok(done)
    }

    /// Error pendiente del backend (y lo limpia), p. ej. un commit SQL fallido.
    pub(crate) fn take_backend_error(&self, context: &str) -> Result<()> {
        // SAFETY: libro vivo; el backend puede ser nulo (libro sin sesión).
        let code = unsafe {
            let be = sys::qof_book_get_backend(self.raw());
            if be.is_null() {
                return Ok(());
            }
            sys::qof_backend_get_error(be)
        };
        if code == sys::ERR_BACKEND_NO_ERR {
            Ok(())
        } else {
            Err(Error::backend(context, code as i32, String::new()))
        }
    }

    /// Borra una transacción. Pide `&mut self`: el compilador garantiza que no
    /// queda ningún otro handle vivo que pudiera apuntar a la memoria liberada.
    pub fn delete_transaction(&mut self, guid: Guid) -> Result<()> {
        self.require_writable()?;
        let t = self.transaction(guid)?;
        t.require_editable()?;
        if t.has_reconciled_splits() {
            return Err(Error::precondition("transaction has reconciled splits"));
        }
        self.before_change()?;
        let raw = t.raw();
        // SAFETY: transacción viva; tras esto no queda ningún handle (préstamo &mut).
        unsafe {
            sys::xaccTransBeginEdit(raw);
            sys::xaccTransDestroy(raw);
            sys::xaccTransCommitEdit(raw);
        }
        Ok(())
    }
}
