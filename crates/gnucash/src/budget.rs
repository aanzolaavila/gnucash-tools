//! Presupuestos (`gnc-budget.h`): montos por cuenta y periodo, y el valor real
//! de cada periodo calculado por el motor.
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::Account;
use crate::book::{Book, Mode, Writable};
use crate::error::{Error, Result};
use crate::ffi;
use crate::schedule::Recurrence;
use crate::types::{Date, Guid, Numeric};

/// Máximo de periodos que admite el diálogo de presupuestos (ADR 0005, G8).
const MAX_PERIODS: u32 = 60;
/// Máximo multiplicador de la recurrencia en ese diálogo.
const MAX_MULTIPLIER: u16 = 250;

/// Presupuesto nuevo.
#[derive(Debug, Clone)]
pub struct NewBudget {
    pub name: String,
    pub description: String,
    /// Número de periodos (1 a 60).
    pub num_periods: u32,
    /// Duración y fase de cada periodo (p. ej. mensual desde el 1 de enero).
    pub recurrence: Recurrence,
}

/// Presupuesto del libro. Handle `Copy`, `!Send`.
#[derive(Clone, Copy)]
pub struct Budget<'b> {
    ptr: NonNull<sys::GncBudget>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl fmt::Debug for Budget<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Budget")
            .field("guid", &self.guid())
            .field("name", &self.name())
            .finish()
    }
}

impl<'b> Budget<'b> {
    /// # Safety
    /// `p` debe ser nulo o un presupuesto vivo del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::GncBudget) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::GncBudget {
        self.ptr.as_ptr()
    }

    pub fn guid(self) -> Guid {
        // SAFETY: presupuesto vivo.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn name(self) -> String {
        // SAFETY: presupuesto vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::gnc_budget_get_name(self.raw())) }
    }
    pub fn description(self) -> String {
        // SAFETY: presupuesto vivo; se copia la cadena.
        unsafe { ffi::copy_str(sys::gnc_budget_get_description(self.raw())) }
    }
    pub fn num_periods(self) -> u32 {
        // SAFETY: presupuesto vivo.
        unsafe { sys::gnc_budget_get_num_periods(self.raw()) }
    }
    pub fn recurrence(self) -> Option<Recurrence> {
        // SAFETY: presupuesto vivo; puntero a su Recurrence interna.
        unsafe {
            let r = sys::gnc_budget_get_recurrence(self.raw());
            if r.is_null() {
                return None;
            }
            Recurrence::from_sys(r)
        }
    }

    fn check_period(self, period: u32) -> Result<()> {
        let n = self.num_periods();
        if period >= n {
            return Err(Error::invalid(format!(
                "period {period} out of range (budget has {n} periods, 0-based)"
            )));
        }
        Ok(())
    }

    /// Primer y último día del periodo `period` (desde 0).
    pub fn period_dates(self, period: u32) -> Result<(Date, Date)> {
        self.check_period(period)?;
        // SAFETY: presupuesto vivo; periodo dentro de rango.
        let (s, e) = unsafe {
            (
                sys::gnc_budget_get_period_start_date(self.raw(), period),
                sys::gnc_budget_get_period_end_date(self.raw(), period),
            )
        };
        let bad = || Error::Unavailable("budget period without a valid date".into());
        Ok((
            Date::from_time64(s).ok_or_else(bad)?,
            Date::from_time64(e).ok_or_else(bad)?,
        ))
    }

    /// Monto presupuestado; `None` si no se fijó.
    pub fn amount(self, account: Account<'_>, period: u32) -> Result<Option<Numeric>> {
        self.check_period(period)?;
        // SAFETY: presupuesto y cuenta vivos; periodo dentro de rango.
        unsafe {
            if sys::gnc_budget_is_account_period_value_set(self.raw(), account.raw(), period) == 0 {
                return Ok(None);
            }
            Ok(Some(Numeric::from_sys(
                sys::gnc_budget_get_account_period_value(self.raw(), account.raw(), period),
            )))
        }
    }

    /// Valor real del periodo según el motor (con subcuentas, sin asientos de
    /// cierre), en el commodity de la cuenta.
    pub fn actual(self, account: Account<'_>, period: u32) -> Result<Numeric> {
        self.check_period(period)?;
        // SAFETY: presupuesto y cuenta vivos; periodo dentro de rango.
        Ok(Numeric::from_sys(unsafe {
            sys::gnc_budget_get_account_period_actual_value(self.raw(), account.raw(), period)
        }))
    }
}

impl<M: Mode> Book<'_, M> {
    /// Presupuestos del libro, ordenados por nombre.
    pub fn budgets(&self) -> Vec<Budget<'_>> {
        // SAFETY: libro vivo; las instancias de la colección son presupuestos.
        let mut v: Vec<_> = unsafe { ffi::collection(self.raw(), c"Budget") }
            .into_iter()
            // SAFETY: elementos de la colección Budget.
            .filter_map(|p| unsafe { Budget::from_raw(p.cast()) })
            .collect();
        v.sort_by_cached_key(|b| (b.name(), b.guid().to_string()));
        v
    }

    pub fn budget(&self, guid: Guid) -> Result<Budget<'_>> {
        let g = guid.to_sys();
        // SAFETY: GUID local válido; libro vivo.
        unsafe { Budget::from_raw(sys::gnc_budget_lookup(&g, self.raw())) }
            .ok_or_else(|| Error::not_found(format!("budget {guid} not found")))
    }
}

impl Book<'_, Writable> {
    pub fn create_budget(&self, new: NewBudget) -> Result<Budget<'_>> {
        self.require_writable()?;
        if new.name.trim().is_empty() {
            return Err(Error::invalid("name is required"));
        }
        if new.num_periods == 0 {
            return Err(Error::invalid("num_periods must be >= 1"));
        }
        if new.num_periods > MAX_PERIODS {
            return Err(Error::invalid(format!(
                "num_periods must be <= {MAX_PERIODS}"
            )));
        }
        if new.recurrence.multiplier == 0 {
            return Err(Error::invalid("recurrence.multiplier must be >= 1"));
        }
        if new.recurrence.multiplier > MAX_MULTIPLIER {
            return Err(Error::invalid(format!(
                "recurrence.multiplier must be <= {MAX_MULTIPLIER}"
            )));
        }
        let name = ffi::cstring("name", &new.name)?;
        let description = ffi::cstring("description", &new.description)?;
        let r = new.recurrence.to_sys();
        self.before_change()?;
        // SAFETY: libro escribible y vivo; set_recurrence copia `r`.
        unsafe {
            let b = sys::gnc_budget_new(self.raw());
            let budget = Budget::from_raw(b)
                .ok_or_else(|| Error::Unavailable("gnc_budget_new failed".into()))?;
            sys::gnc_budget_begin_edit(b);
            sys::gnc_budget_set_name(b, name.as_ptr());
            sys::gnc_budget_set_description(b, description.as_ptr());
            sys::gnc_budget_set_num_periods(b, new.num_periods);
            sys::gnc_budget_set_recurrence(b, &r);
            sys::gnc_budget_commit_edit(b);
            Ok(budget)
        }
    }

    /// Fija (o con `None` borra) el monto de `account` en `period`.
    pub fn set_budget_amount(
        &self,
        budget: Budget<'_>,
        account: Account<'_>,
        period: u32,
        amount: Option<Numeric>,
    ) -> Result<()> {
        self.require_writable()?;
        budget.check_period(period)?;
        if account.is_root() {
            return Err(Error::invalid("the root account cannot be budgeted"));
        }
        self.before_change()?;
        // SAFETY: presupuesto y cuenta vivos del libro; periodo en rango.
        unsafe {
            match amount {
                Some(n) => sys::gnc_budget_set_account_period_value(
                    budget.raw(),
                    account.raw(),
                    period,
                    n.to_sys(),
                ),
                None => {
                    sys::gnc_budget_unset_account_period_value(budget.raw(), account.raw(), period)
                }
            }
        }
        Ok(())
    }
}
