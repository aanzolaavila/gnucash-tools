//! El libro abierto. El parámetro de tipo `M` (`ReadOnly` / `Writable`)
//! decide en compilación qué operaciones existen.
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::Account;
use crate::backup::SessionBackup;
use crate::commodity::{Commodity, Currency};
use crate::error::{Error, Result};
use crate::ffi;
use crate::transaction::Transaction;
use crate::types::{Date, Guid};

mod sealed {
    pub trait Sealed {}
}

/// Modo de acceso al libro. Sellado: solo existen [`ReadOnly`] y [`Writable`].
pub trait Mode: sealed::Sealed {}

/// Solo lectura: las operaciones de escritura no existen para este tipo.
#[derive(Debug)]
pub enum ReadOnly {}
/// Lectura y escritura.
#[derive(Debug)]
pub enum Writable {}

impl sealed::Sealed for ReadOnly {}
impl sealed::Sealed for Writable {}
impl Mode for ReadOnly {}
impl Mode for Writable {}

/// Referencia a una cuenta por GUID o por nombre completo (`Activos:Banco`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountRef {
    Guid(Guid),
    FullName(String),
}

/// Libro abierto dentro del hilo del motor. `!Send` y `!Sync`.
pub struct Book<'s, M: Mode> {
    ptr: NonNull<sys::QofBook>,
    backup: &'s SessionBackup,
    // &'s mut: vive solo dentro del closure de EngineCtx; *mut (): !Send/!Sync.
    _marker: PhantomData<(&'s mut (), M, *mut ())>,
}

impl<M: Mode> fmt::Debug for Book<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Book").field("ptr", &self.ptr).finish()
    }
}

impl<'s, M: Mode> Book<'s, M> {
    /// # Safety
    /// `ptr` debe ser el libro de una sesión abierta en este hilo, que siga
    /// abierta mientras viva el `Book`.
    pub(crate) unsafe fn from_raw(ptr: NonNull<sys::QofBook>, backup: &'s SessionBackup) -> Self {
        Self {
            ptr,
            backup,
            _marker: PhantomData,
        }
    }

    pub(crate) fn raw(&self) -> *mut sys::QofBook {
        self.ptr.as_ptr()
    }

    /// Cuenta raíz (oculta) del árbol.
    pub fn root_account(&self) -> Account<'_> {
        // SAFETY: libro vivo; la raíz siempre existe (se crea si falta).
        unsafe { Account::from_raw(sys::gnc_book_get_root_account(self.raw())) }
            .expect("book without root account")
    }

    /// Todas las cuentas (sin la raíz), en el orden de la GUI.
    pub fn accounts(&self) -> Vec<Account<'_>> {
        // SAFETY: devuelve una lista nueva de punteros a cuentas vivas.
        let list = unsafe {
            ffi::OwnedList::from_raw(sys::gnc_account_get_descendants_sorted(
                self.root_account().raw(),
            ))
        };
        // SAFETY: los elementos son cuentas del libro.
        list.iter()
            .filter_map(|p| unsafe { Account::from_raw(p.cast()) })
            .collect()
    }

    pub fn account(&self, r: &AccountRef) -> Result<Account<'_>> {
        let (p, label) = match r {
            AccountRef::Guid(g) => {
                let g = g.to_sys();
                // SAFETY: GUID local válido; libro vivo.
                (
                    unsafe { sys::xaccAccountLookup(&g, self.raw()) },
                    g_label(r),
                )
            }
            AccountRef::FullName(name) => {
                let c = ffi::cstring("account.full_name", name)?;
                // SAFETY: raíz viva; cadena válida.
                let p = unsafe {
                    sys::gnc_account_lookup_by_full_name(self.root_account().raw(), c.as_ptr())
                };
                (p, name.clone())
            }
        };
        // SAFETY: nulo o cuenta del libro.
        unsafe { Account::from_raw(p) }
            .ok_or_else(|| Error::not_found(format!("account '{label}' not found")))
    }

    pub fn commodity(&self, namespace: &str, mnemonic: &str) -> Result<Commodity<'_>> {
        if namespace.is_empty() || mnemonic.is_empty() {
            return Err(Error::invalid(
                "commodity namespace and mnemonic are required",
            ));
        }
        let (ns, mn) = (
            ffi::cstring("namespace", namespace)?,
            ffi::cstring("mnemonic", mnemonic)?,
        );
        // SAFETY: libro vivo; cadenas válidas.
        let p = unsafe {
            sys::gnc_commodity_table_lookup(
                sys::gnc_commodity_table_get_table(self.raw()),
                ns.as_ptr(),
                mn.as_ptr(),
            )
        };
        // SAFETY: nulo o commodity del libro.
        unsafe { Commodity::from_raw(p) }
            .ok_or_else(|| Error::not_found(format!("commodity {namespace}:{mnemonic} not found")))
    }

    /// Moneda ISO 4217 (namespace `CURRENCY`).
    pub fn currency(&self, iso: &str) -> Result<Currency<'_>> {
        let ns = std::str::from_utf8(&sys::GNC_COMMODITY_NS_CURRENCY[..8]).expect("ascii");
        Currency::try_from(self.commodity(ns, iso)?)
    }

    pub fn transaction(&self, guid: Guid) -> Result<Transaction<'_>> {
        let g = guid.to_sys();
        // SAFETY: GUID local válido; libro vivo.
        let p = unsafe { sys::xaccTransLookup(&g, self.raw()) };
        // SAFETY: nulo o transacción del libro.
        unsafe { Transaction::from_raw(p) }
            .ok_or_else(|| Error::not_found(format!("transaction {guid} not found")))
    }

    /// Bandera de solo lectura del propio libro (p. ej. sesión `READ_ONLY`).
    pub fn is_read_only(&self) -> bool {
        // SAFETY: libro vivo.
        unsafe { sys::qof_book_is_readonly(self.raw()) != 0 }
    }

    /// Umbral "días hasta solo lectura" de las propiedades del libro.
    pub fn auto_read_only_before(&self) -> Option<Date> {
        // SAFETY: libro vivo; el GDate devuelto es nuestro y se libera aquí.
        unsafe {
            if sys::qof_book_uses_autoreadonly(self.raw()) == 0 {
                return None;
            }
            let g = sys::qof_book_get_autoreadonly_gdate(self.raw());
            if g.is_null() {
                return None;
            }
            let d = Date::from_gdate(&*g);
            sys::g_date_free(g);
            d
        }
    }

    /// Separador de nombres de cuenta configurado en el motor.
    pub fn account_separator(&self) -> String {
        // SAFETY: cadena estática del motor.
        unsafe { ffi::copy_str(sys::gnc_get_account_separator_string()) }
    }
}

impl Book<'_, Writable> {
    pub(crate) fn require_writable(&self) -> Result<()> {
        if self.is_read_only() {
            return Err(Error::precondition("book is read-only"));
        }
        Ok(())
    }

    /// Toda operación que modifica el libro la llama después de validar y justo
    /// antes de tocar el motor: hace la copia de seguridad si aún falta.
    pub(crate) fn before_change(&self) -> Result<()> {
        self.backup.before_change()
    }

    /// Fecha admisible para una transacción nueva: dentro del rango del
    /// registro de la GUI (ADR 0005, G3) y no anterior al umbral de solo
    /// lectura del libro.
    pub(crate) fn require_postable_date(&self, date: Date) -> Result<()> {
        // El máximo (9999) ya lo garantiza `Date`.
        if date.year() < MIN_POST_YEAR {
            return Err(Error::invalid(format!(
                "post date {date} is out of the range {MIN_POST_YEAR}-01-01 - 9999-12-31"
            )));
        }
        match self.auto_read_only_before() {
            Some(limit) if date < limit => Err(Error::precondition(format!(
                "post date {date} is before the book's auto-read-only threshold {limit}"
            ))),
            _ => Ok(()),
        }
    }
}

/// Primer año que acepta el registro de GnuCash (`gnc_gdate_in_valid_range`).
const MIN_POST_YEAR: i32 = 1400;

fn g_label(r: &AccountRef) -> String {
    match r {
        AccountRef::Guid(g) => g.to_string(),
        AccountRef::FullName(n) => n.clone(),
    }
}
