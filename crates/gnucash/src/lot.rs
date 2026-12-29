//! Conciliación de splits y lotes (`GNCLot`): agrupan splits de una cuenta,
//! p. ej. compras y ventas de una acción para calcular ganancias.
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::Account;
use crate::book::{Book, Mode, Writable};
use crate::error::{Error, Result};
use crate::ffi::{self, ListIter, OwnedList};
use crate::transaction::{ReconcileState, Split};
use crate::types::{AccountType, Date, Guid, Numeric};

/// Lote de una cuenta. Handle `Copy`, `!Send`, atado al préstamo del libro.
#[derive(Clone, Copy)]
pub struct Lot<'b> {
    ptr: NonNull<sys::GNCLot>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Lot<'b> {
    /// # Safety
    /// `p` debe ser nulo o un lote vivo del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::GNCLot) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::GNCLot {
        self.ptr.as_ptr()
    }

    pub fn guid(self) -> Guid {
        // SAFETY: lote vivo (es un QofInstance).
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn title(self) -> String {
        // SAFETY: lote vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::gnc_lot_get_title(self.raw())) }
    }
    pub fn account(self) -> Option<Account<'b>> {
        // SAFETY: lote vivo; su cuenta es del mismo libro.
        unsafe { Account::from_raw(sys::gnc_lot_get_account(self.raw())) }
    }
    /// Suma de las cantidades de sus splits, en el commodity de la cuenta.
    pub fn balance(self) -> Numeric {
        // SAFETY: lote vivo.
        Numeric::from_sys(unsafe { sys::gnc_lot_get_balance(self.raw()) })
    }
    /// Cerrado = tiene splits y su balance es cero.
    pub fn is_closed(self) -> bool {
        // SAFETY: lote vivo.
        unsafe { sys::gnc_lot_is_closed(self.raw()) != 0 }
    }
    pub fn splits(self) -> Vec<Split<'b>> {
        // SAFETY: lista interna del lote (no se libera); se recorre de
        // inmediato, sin modificar el lote.
        unsafe { ListIter::new(sys::gnc_lot_get_split_list(self.raw())) }
            // SAFETY: los elementos son splits del lote, del mismo libro.
            .filter_map(|p| unsafe { Split::from_raw(p.cast()) })
            .collect()
    }
}

impl PartialEq for Lot<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl fmt::Debug for Lot<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lot({})", self.guid())
    }
}

impl<'b> Split<'b> {
    /// Lote al que pertenece el split, si alguno.
    pub fn lot(self) -> Option<Lot<'b>> {
        // SAFETY: split vivo; devuelve nulo o un lote del mismo libro.
        unsafe { Lot::from_raw(sys::xaccSplitGetLot(self.raw())) }
    }
}

impl<'b> Account<'b> {
    /// Lotes de la cuenta.
    pub fn lots(self) -> Vec<Lot<'b>> {
        // SAFETY: xaccAccountGetLotList devuelve una copia del contenedor que
        // nos toca liberar; los lotes son de la cuenta.
        let list = unsafe { OwnedList::from_raw(sys::xaccAccountGetLotList(self.raw())) };
        list.iter()
            // SAFETY: los elementos son lotes vivos del mismo libro.
            .filter_map(|p| unsafe { Lot::from_raw(p.cast()) })
            .collect()
    }
}

impl<M: Mode> Book<'_, M> {
    pub fn split(&self, guid: Guid) -> Result<Split<'_>> {
        let g = guid.to_sys();
        // SAFETY: GUID local válido; libro vivo; nulo o split del libro.
        unsafe { Split::from_raw(sys::xaccSplitLookup(&g, self.raw())) }
            .ok_or_else(|| Error::not_found(format!("split {guid} not found")))
    }

    pub fn lot(&self, guid: Guid) -> Result<Lot<'_>> {
        let g = guid.to_sys();
        // SAFETY: GUID local válido; libro vivo; nulo o lote del libro.
        unsafe { Lot::from_raw(sys::gnc_lot_lookup(&g, self.raw())) }
            .ok_or_else(|| Error::not_found(format!("lot {guid} not found")))
    }
}

impl Book<'_, Writable> {
    /// Cambia el estado de conciliación de un split, como el registro de
    /// GnuCash. `date` solo aplica a "y" (conciliado); si falta, se usa el
    /// momento actual. "v" no se acepta: anular es otra operación.
    ///
    /// Quitarle el estado "y" a un split pide `confirm_unreconcile`: la GUI lo
    /// pregunta porque dificulta conciliaciones futuras (ADR 0005, C1).
    pub fn set_reconcile_state(
        &self,
        split: Guid,
        state: ReconcileState,
        date: Option<Date>,
        confirm_unreconcile: bool,
    ) -> Result<Split<'_>> {
        self.require_writable()?;
        let s = self.split(split)?;
        match state {
            ReconcileState::Void => {
                return Err(Error::invalid(
                    "reconcile state 'v' is set by voiding the transaction",
                ));
            }
            ReconcileState::Unknown(c) => {
                return Err(Error::invalid(format!(
                    "invalid reconcile state '{}'",
                    c as char
                )));
            }
            ReconcileState::Reconciled => {}
            _ if date.is_some() => {
                return Err(Error::invalid(
                    "date_reconciled only applies to reconcile state 'y'",
                ));
            }
            _ => {}
        }
        if s.reconcile_state() == ReconcileState::Void {
            return Err(Error::precondition("split belongs to a voided transaction"));
        }
        let t = s.transaction();
        t.require_editable()?;
        if s.reconcile_state() == ReconcileState::Reconciled
            && state != ReconcileState::Reconciled
            && !confirm_unreconcile
        {
            return Err(Error::precondition(
                "split is reconciled; set confirm_unreconcile to unreconcile it",
            ));
        }
        let when = match (state, date) {
            (ReconcileState::Reconciled, Some(d)) => Some(d.to_time64_neutral()),
            (ReconcileState::Reconciled, None) => {
                // SAFETY: solo lee el reloj; acepta un puntero nulo.
                Some(unsafe { sys::gnc_time(std::ptr::null_mut()) })
            }
            _ => None,
        };
        let c = state.as_char() as u8 as std::ffi::c_char;
        self.before_change()?;
        // SAFETY: split y transacción vivos; edición abierta y cerrada en un
        // solo bloque sin salidas intermedias.
        unsafe {
            sys::xaccTransBeginEdit(t.raw());
            sys::xaccSplitSetReconcile(s.raw(), c);
            if let Some(when) = when {
                sys::xaccSplitSetDateReconciledSecs(s.raw(), when);
            }
            sys::xaccTransCommitEdit(t.raw());
        }
        self.take_backend_error("set reconcile state")?;
        Ok(s)
    }

    /// Crea un lote vacío en `account`.
    pub fn create_lot<'b>(&'b self, account: Account<'b>, title: &str) -> Result<Lot<'b>> {
        self.require_writable()?;
        if account.is_root() {
            return Err(Error::precondition("the root account cannot hold lots"));
        }
        let title = ffi::cstring("title", title)?;
        self.before_change()?;
        // SAFETY: libro escribible y vivo; lote nuevo editado y confirmado en
        // un solo bloque. xaccAccountInsertLot abre y cierra la edición de la
        // cuenta.
        let lot = unsafe {
            let lot = sys::gnc_lot_new(self.raw());
            sys::gnc_lot_begin_edit(lot);
            sys::gnc_lot_set_title(lot, title.as_ptr());
            sys::xaccAccountInsertLot(account.raw(), lot);
            sys::gnc_lot_commit_edit(lot);
            Lot::from_raw(lot).ok_or_else(|| Error::Unavailable("gnc_lot_new failed".into()))?
        };
        self.take_backend_error("create lot")?;
        Ok(lot)
    }

    /// Asigna un split a un lote (lo saca del lote anterior, si tenía). El
    /// split debe ser de la misma cuenta que el lote.
    pub fn add_split_to_lot(&self, lot: Guid, split: Guid) -> Result<Lot<'_>> {
        self.require_writable()?;
        let l = self.lot(lot)?;
        let s = self.split(split)?;
        if s.account() != l.account() {
            return Err(Error::precondition(
                "split and lot belong to different accounts",
            ));
        }
        let t = s.transaction();
        t.require_editable()?;
        if s.lot() == Some(l) {
            return Ok(l);
        }
        // El visor de lotes no ofrece los splits sin cantidad (los que registran
        // ganancias), salvo en A/R y A/P (ADR 0005, G9).
        let business = s
            .account()
            .and_then(Account::account_type)
            .is_some_and(AccountType::is_ar_ap);
        if s.amount().is_zero() && !business {
            return Err(Error::precondition(
                "a split with zero amount cannot be added to a lot",
            ));
        }
        self.before_change()?;
        // SAFETY: lote, split y transacción vivos. La edición de la
        // transacción hace que el backend guarde el lot_guid del split.
        unsafe {
            sys::xaccTransBeginEdit(t.raw());
            sys::gnc_lot_add_split(l.raw(), s.raw());
            sys::xaccTransCommitEdit(t.raw());
        }
        self.take_backend_error("add split to lot")?;
        Ok(l)
    }
}
