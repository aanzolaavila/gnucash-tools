use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::error::{Error, Result};
use crate::ffi;
use crate::types::Numeric;

/// Commodity del libro (moneda, acción, fondo…). Handle `Copy` y `!Send`
/// atado al préstamo del libro.
#[derive(Clone, Copy)]
pub struct Commodity<'b> {
    ptr: NonNull<sys::gnc_commodity>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl<'b> Commodity<'b> {
    /// # Safety
    /// `p` debe ser nulo o un commodity vivo del libro prestado por `'b`.
    pub(crate) unsafe fn from_raw(p: *mut sys::gnc_commodity) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    pub(crate) fn raw(self) -> *mut sys::gnc_commodity {
        self.ptr.as_ptr()
    }
    pub fn namespace(self) -> String {
        // SAFETY: commodity vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::gnc_commodity_get_namespace(self.raw())) }
    }
    pub fn mnemonic(self) -> String {
        // SAFETY: commodity vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::gnc_commodity_get_mnemonic(self.raw())) }
    }
    /// Unidad mínima: 100 para USD (centavos), 1 para COP, etc.
    pub fn fraction(self) -> i64 {
        // SAFETY: commodity vivo.
        unsafe { sys::gnc_commodity_get_fraction(self.raw()) }.into()
    }
    pub fn is_currency(self) -> bool {
        // SAFETY: commodity vivo.
        unsafe { sys::gnc_commodity_is_currency(self.raw()) != 0 }
    }
}

impl PartialEq for Commodity<'_> {
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: ambos vivos.
        unsafe { sys::gnc_commodity_equal(self.raw(), other.raw()) != 0 }
    }
}

impl fmt::Debug for Commodity<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Commodity({}:{})", self.namespace(), self.mnemonic())
    }
}

/// Commodity que se sabe que es una moneda (obtenible solo vía `TryFrom`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Currency<'b>(Commodity<'b>);

impl<'b> TryFrom<Commodity<'b>> for Currency<'b> {
    type Error = Error;
    fn try_from(c: Commodity<'b>) -> Result<Self> {
        if !c.is_currency() {
            return Err(Error::invalid(format!(
                "{} is not a currency",
                c.mnemonic()
            )));
        }
        Ok(Self(c))
    }
}

impl<'b> Currency<'b> {
    pub fn commodity(self) -> Commodity<'b> {
        self.0
    }
    pub fn iso_code(self) -> String {
        self.0.mnemonic()
    }
}

/// Monto exacto en un commodity concreto, ya llevado a su fracción. Solo se
/// construye si la conversión es exacta: nunca se redondea un monto.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Money<'b> {
    value: Numeric,
    commodity: Commodity<'b>,
}

impl<'b> Money<'b> {
    pub fn new(value: Numeric, commodity: Commodity<'b>) -> Result<Self> {
        let fraction = commodity.fraction();
        let exact = value.exact_in(fraction).ok_or_else(|| {
            Error::invalid(format!(
                "{value} {} cannot be represented exactly with fraction 1/{fraction}",
                commodity.mnemonic()
            ))
        })?;
        Ok(Self {
            value: exact,
            commodity,
        })
    }
    pub fn value(self) -> Numeric {
        self.value
    }
    pub fn commodity(self) -> Commodity<'b> {
        self.commodity
    }
}
