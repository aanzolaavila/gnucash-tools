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
    fn raw(self) -> *mut sys::Transaction {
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
}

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

#[derive(Clone, Copy)]
pub struct Split<'b> {
    ptr: NonNull<sys::Split>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Split<'b> {
    /// # Safety
    /// `p` debe ser nulo o un split vivo del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::Split) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::Split {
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
    amount: Money<'b>,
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
            splits: Vec::new(),
            _state: PhantomData,
        }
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
            value
        } else {
            let a = input.amount.ok_or_else(|| {
                Error::invalid(format!(
                    "{at}.amount is required: account commodity {} differs from {}",
                    acc_comm.mnemonic(),
                    self.currency.iso_code()
                ))
            })?;
            let a = Money::new(a, acc_comm).map_err(|e| prefix(&at, "amount", e))?;
            let (v, n) = (value.value(), a.value());
            if v.is_zero() != n.is_zero() || v.is_negative() != n.is_negative() {
                return Err(Error::invalid(format!(
                    "{at}: amount and value must have the same sign"
                )));
            }
            a
        };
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
            splits,
            ..
        } = self;
        Ok(TxBuilder {
            currency,
            post_date,
            num,
            description,
            notes,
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

impl<'s> Book<'s, Writable> {
    /// Confirma una transacción cuadrada en un único ciclo de edición.
    pub fn commit_transaction<'b>(
        &'b self,
        tx: TxBuilder<'b, Balanced>,
    ) -> Result<Transaction<'b>> {
        self.require_writable()?;
        self.require_not_auto_read_only(tx.post_date)?;

        // Todo lo que puede fallar ocurre antes de tocar el motor.
        let num = ffi::cstring("num", &tx.num)?;
        let description = ffi::cstring("description", &tx.description)?;
        let notes = ffi::cstring("notes", &tx.notes)?;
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

        // SAFETY: libro escribible y vivo en este hilo.
        let edit = unsafe { NewTransactionEdit::begin(self.raw()) };
        let t = edit.trans;
        // SAFETY: edición abierta sobre `t`; cuentas y commodities son del libro.
        unsafe {
            sys::xaccTransSetCurrency(t, tx.currency.commodity().raw());
            sys::xaccTransSetDatePostedGDate(t, tx.post_date.to_gdate());
            sys::xaccTransSetDateEnteredSecs(t, sys::gnc_time(std::ptr::null_mut()));
            sys::xaccTransSetNum(t, num.as_ptr());
            sys::xaccTransSetDescription(t, description.as_ptr());
            if !tx.notes.is_empty() {
                sys::xaccTransSetNotes(t, notes.as_ptr());
            }
            for (s, (memo, action)) in tx.splits.iter().zip(&texts) {
                let sp = sys::xaccMallocSplit(self.raw());
                sys::xaccSplitSetParent(sp, t);
                // La cuenta va antes del amount: el motor usa su fracción.
                sys::xaccSplitSetAccount(sp, s.account.account().raw());
                sys::xaccSplitSetValue(sp, s.value.value().to_sys());
                sys::xaccSplitSetAmount(sp, s.amount.value().to_sys());
                sys::xaccSplitSetMemo(sp, memo.as_ptr());
                if !s.action.is_empty() {
                    sys::xaccSplitSetAction(sp, action.as_ptr());
                }
            }
        }
        let t = edit.commit();
        // SAFETY: transacción recién confirmada en este libro.
        unsafe { Transaction::from_raw(t) }
            .ok_or_else(|| Error::Unavailable("xaccMallocTransaction failed".into()))
    }

    /// Borra una transacción. Pide `&mut self`: el compilador garantiza que no
    /// queda ningún otro handle vivo que pudiera apuntar a la memoria liberada.
    pub fn delete_transaction(&mut self, guid: Guid) -> Result<()> {
        self.require_writable()?;
        let t = self.transaction(guid)?;
        if let Some(why) = t.read_only_reason() {
            return Err(Error::precondition(format!(
                "transaction is read-only: {why}"
            )));
        }
        if t.is_read_only_by_posted_date() {
            return Err(Error::precondition(
                "transaction is before the book's auto-read-only threshold",
            ));
        }
        if t.has_reconciled_splits() {
            return Err(Error::precondition("transaction has reconciled splits"));
        }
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
