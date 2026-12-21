use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::book::{Book, Writable};
use crate::commodity::Commodity;
use crate::error::{Error, Result};
use crate::ffi::{self, GString, OwnedList};
use crate::types::{AccountType, Guid, Numeric};

/// Cuenta del libro. Handle `Copy`, `!Send`, atado al préstamo del libro:
/// no puede sobrevivir al closure de lectura/escritura ni cruzar hilos.
#[derive(Clone, Copy)]
pub struct Account<'b> {
    ptr: NonNull<sys::Account>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Account<'b> {
    /// # Safety
    /// `p` debe ser nulo o una cuenta viva del libro prestado por `'b`.
    pub(crate) unsafe fn from_raw(p: *mut sys::Account) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    pub(crate) fn raw(self) -> *mut sys::Account {
        self.ptr.as_ptr()
    }

    pub fn guid(self) -> Guid {
        // SAFETY: cuenta viva.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn name(self) -> String {
        // SAFETY: cuenta viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccAccountGetName(self.raw())) }
    }
    pub fn full_name(self) -> String {
        // SAFETY: gnc_account_get_full_name devuelve memoria nueva (g_free).
        unsafe { GString::from_raw(sys::gnc_account_get_full_name(self.raw())) }.to_string_lossy()
    }
    /// `None` solo si GnuCash devolviera un tipo desconocido.
    pub fn account_type(self) -> Option<AccountType> {
        // SAFETY: cuenta viva.
        AccountType::from_sys(unsafe { sys::xaccAccountGetType(self.raw()) })
    }
    pub fn commodity(self) -> Option<Commodity<'b>> {
        // SAFETY: cuenta viva; su commodity pertenece al mismo libro.
        unsafe { Commodity::from_raw(sys::xaccAccountGetCommodity(self.raw())) }
    }
    /// Padre, excepto si es la raíz oculta.
    pub fn parent(self) -> Option<Account<'b>> {
        // SAFETY: cuenta viva; el padre pertenece al mismo libro.
        let p = unsafe { Account::from_raw(sys::gnc_account_get_parent(self.raw())) }?;
        (!p.is_root()).then_some(p)
    }
    pub fn is_root(self) -> bool {
        self.account_type() == Some(AccountType::Root)
    }
    pub fn children(self) -> Vec<Account<'b>> {
        // SAFETY: lista nueva de cuentas vivas del mismo libro.
        let list = unsafe { OwnedList::from_raw(sys::gnc_account_get_children(self.raw())) };
        // SAFETY: los elementos son cuentas del libro.
        list.iter()
            .filter_map(|p| unsafe { Account::from_raw(p.cast()) })
            .collect()
    }
    pub fn code(self) -> String {
        // SAFETY: cuenta viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccAccountGetCode(self.raw())) }
    }
    pub fn description(self) -> String {
        // SAFETY: cuenta viva; se copia la cadena.
        unsafe { ffi::copy_str(sys::xaccAccountGetDescription(self.raw())) }
    }
    pub fn is_placeholder(self) -> bool {
        // SAFETY: cuenta viva.
        unsafe { sys::xaccAccountGetPlaceholder(self.raw()) != 0 }
    }
    pub fn is_hidden(self) -> bool {
        // SAFETY: cuenta viva.
        unsafe { sys::xaccAccountGetHidden(self.raw()) != 0 }
    }
    /// Saldo propio (sin subcuentas), en el commodity de la cuenta.
    pub fn balance(self) -> Numeric {
        // SAFETY: cuenta viva.
        Numeric::from_sys(unsafe { sys::xaccAccountGetBalance(self.raw()) })
    }
}

impl PartialEq for Account<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl fmt::Debug for Account<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Account({})", self.full_name())
    }
}

/// Cuenta que puede recibir splits: no es placeholder ni la raíz. Solo se
/// obtiene con `TryFrom`, así que un split en una cuenta placeholder no se
/// puede ni construir.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PostableAccount<'b>(Account<'b>);

impl<'b> TryFrom<Account<'b>> for PostableAccount<'b> {
    type Error = Error;
    fn try_from(a: Account<'b>) -> Result<Self> {
        if a.is_root() {
            return Err(Error::precondition("the root account cannot hold splits"));
        }
        if a.is_placeholder() {
            return Err(Error::precondition(format!(
                "account '{}' is a placeholder and cannot hold splits",
                a.full_name()
            )));
        }
        Ok(Self(a))
    }
}

impl<'b> PostableAccount<'b> {
    pub fn account(self) -> Account<'b> {
        self.0
    }
}

/// Especificación de una cuenta nueva.
#[derive(Debug, Clone)]
pub struct NewAccount<'b> {
    pub name: String,
    pub account_type: AccountType,
    pub commodity: Commodity<'b>,
    /// `None` = cuenta de primer nivel.
    pub parent: Option<Account<'b>>,
    pub code: String,
    pub description: String,
    pub placeholder: bool,
}

impl<'s> Book<'s, Writable> {
    /// Crea una cuenta aplicando las reglas de la GUI: nombre sin separador,
    /// tipo compatible con el padre y sin hermanos con el mismo nombre.
    pub fn create_account<'b>(&'b self, spec: NewAccount<'b>) -> Result<Account<'b>> {
        self.require_writable()?;
        if spec.name.is_empty() {
            return Err(Error::invalid("account name is required"));
        }
        let sep = self.account_separator();
        if spec.name.contains(&sep) {
            return Err(Error::invalid(format!(
                "account name must not contain the separator '{sep}'"
            )));
        }
        if spec.account_type == AccountType::Root {
            return Err(Error::invalid("cannot create another ROOT account"));
        }
        let parent = spec.parent.unwrap_or_else(|| self.root_account());
        if let (false, Some(pt)) = (parent.is_root(), parent.account_type()) {
            if !pt.accepts_child(spec.account_type) {
                return Err(Error::invalid(format!(
                    "account type {} is not compatible with parent type {}",
                    spec.account_type.as_str(),
                    pt.as_str()
                )));
            }
        }
        if parent.children().iter().any(|c| c.name() == spec.name) {
            return Err(Error::AlreadyExists(format!(
                "an account named '{}' already exists there",
                spec.name
            )));
        }
        // Todas las conversiones que pueden fallar ocurren antes de tocar el motor.
        let name = ffi::cstring("name", &spec.name)?;
        let code = ffi::cstring("code", &spec.code)?;
        let description = ffi::cstring("description", &spec.description)?;

        // SAFETY: libro escribible y vivo; cuenta nueva editada y confirmada
        // en un solo bloque sin puntos de salida intermedios.
        unsafe {
            let acc = sys::xaccMallocAccount(self.raw());
            sys::xaccAccountBeginEdit(acc);
            sys::xaccAccountSetName(acc, name.as_ptr());
            sys::xaccAccountSetType(acc, spec.account_type.to_sys());
            sys::xaccAccountSetCommodity(acc, spec.commodity.raw());
            sys::xaccAccountSetCode(acc, code.as_ptr());
            sys::xaccAccountSetDescription(acc, description.as_ptr());
            sys::xaccAccountSetPlaceholder(acc, spec.placeholder.into());
            sys::gnc_account_append_child(parent.raw(), acc);
            sys::xaccAccountCommitEdit(acc);
            Account::from_raw(acc)
                .ok_or_else(|| Error::Unavailable("xaccMallocAccount failed".into()))
        }
    }
}
