//! Tipos de valor puros: no dependen del motor y se validan al construirse.
use std::fmt;
use std::str::FromStr;

use gnucash_sys as sys;

use crate::error::{Error, Result};

// ---------------------------------------------------------------- Guid

/// GUID de una entidad de GnuCash. Solo existe si se parseó correctamente.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Guid([u8; 16]);

impl Guid {
    pub(crate) fn to_sys(self) -> sys::GncGUID {
        sys::GncGUID { reserved: self.0 }
    }

    /// # Safety
    /// `g` debe apuntar a un `GncGUID` válido.
    pub(crate) unsafe fn from_sys(g: *const sys::GncGUID) -> Self {
        // SAFETY: garantizado por el contrato.
        Self(unsafe { (*g).reserved })
    }

    /// GUID de cualquier `QofInstance` (cuenta, transacción, split, precio).
    ///
    /// # Safety
    /// `instance` debe ser un `QofInstance` vivo.
    pub(crate) unsafe fn of(instance: *const std::ffi::c_void) -> Self {
        // SAFETY: qof_entity_get_guid devuelve un puntero al GUID interno.
        unsafe { Self::from_sys(sys::qof_entity_get_guid(instance)) }
    }
}

impl FromStr for Guid {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let bad = || Error::invalid(format!("invalid GUID '{s}' (expected 32 hex chars)"));
        if s.len() != 32 || !s.is_ascii() {
            return Err(bad());
        }
        let mut out = [0u8; 16];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
        }
        Ok(Self(out))
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Guid({self})")
    }
}

// ---------------------------------------------------------------- Numeric

/// Número racional exacto (`gnc_numeric`) con denominador positivo.
/// Nunca hay `f64` en el camino de un monto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numeric {
    num: i64,
    denom: i64,
}

impl Numeric {
    pub fn new(num: i64, denom: i64) -> Result<Self> {
        if denom <= 0 {
            return Err(Error::invalid("denom must be > 0"));
        }
        Ok(Self { num, denom })
    }
    pub fn num(self) -> i64 {
        self.num
    }
    pub fn denom(self) -> i64 {
        self.denom
    }
    pub fn is_zero(self) -> bool {
        self.num == 0
    }
    pub fn is_negative(self) -> bool {
        self.num < 0
    }
    pub(crate) fn to_sys(self) -> sys::gnc_numeric {
        sys::gnc_numeric_new(self.num, self.denom)
    }
    pub(crate) fn from_sys(n: sys::gnc_numeric) -> Self {
        Self {
            num: n.num,
            denom: n.denom,
        }
    }

    /// Convierte a denominador `fraction` sin redondear: si no es exacto, error.
    pub(crate) fn exact_in(self, fraction: i64) -> Option<Self> {
        // SAFETY: función pura sobre valores.
        let r = unsafe {
            sys::gnc_numeric_convert(self.to_sys(), fraction, sys::GNC_HOW_RND_NEVER as i32)
        };
        // SAFETY: función pura sobre valores.
        (unsafe { sys::gnc_numeric_check(r) } == sys::GNC_ERROR_OK).then(|| Self::from_sys(r))
    }
}

impl fmt::Display for Numeric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.denom)
    }
}

// ---------------------------------------------------------------- Date

/// Fecha calendario válida (sin hora). GnuCash la guarda como "neutral time".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Result<Self> {
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let max = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 0,
        };
        if !(1..=9999).contains(&year) || day == 0 || day > max {
            return Err(Error::invalid(format!(
                "invalid date {year:04}-{month:02}-{day:02}"
            )));
        }
        Ok(Self {
            year,
            month: month as u8,
            day: day as u8,
        })
    }
    pub fn year(self) -> i32 {
        self.year
    }
    pub fn month(self) -> u32 {
        self.month.into()
    }
    pub fn day(self) -> u32 {
        self.day.into()
    }

    pub(crate) fn to_gdate(self) -> sys::GDate {
        let mut g = sys::GDate::default();
        // SAFETY: `g` es un GDate local; la fecha ya fue validada.
        unsafe {
            sys::g_date_clear(&mut g, 1);
            sys::g_date_set_dmy(&mut g, self.day, self.month.into(), self.year as u16);
        }
        g
    }

    pub(crate) fn from_gdate(g: &sys::GDate) -> Option<Self> {
        // SAFETY: lectura de un GDate inicializado por GnuCash o por nosotros.
        unsafe {
            if sys::g_date_valid(g) == 0 {
                return None;
            }
            Self::new(
                sys::g_date_get_year(g).into(),
                sys::g_date_get_month(g),
                sys::g_date_get_day(g).into(),
            )
            .ok()
        }
    }

    pub(crate) fn to_time64_neutral(self) -> sys::time64 {
        // SAFETY: función pura; la fecha ya es válida.
        unsafe { sys::gnc_dmy2time64_neutral(self.day.into(), self.month.into(), self.year) }
    }

    /// Último segundo del día (hora local), para saldos "al final del día".
    pub(crate) fn to_time64_end(self) -> sys::time64 {
        // SAFETY: función pura sobre día/mes/año ya validados.
        unsafe { sys::gnc_dmy2time64_end(self.day() as i32, self.month() as i32, self.year()) }
    }

    pub(crate) fn from_time64(t: sys::time64) -> Option<Self> {
        // SAFETY: función pura.
        Self::from_gdate(&unsafe { sys::time64_to_gdate(t) })
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

// ---------------------------------------------------------------- AccountType

/// Tipo de cuenta. Los tipos bancarios heredados (CHECKING, SAVINGS, …) se
/// leen como `Bank`/`Credit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountType {
    Bank,
    Cash,
    Asset,
    Credit,
    Liability,
    Stock,
    Mutual,
    Currency,
    Income,
    Expense,
    Equity,
    Receivable,
    Payable,
    Root,
    Trading,
}

impl AccountType {
    pub(crate) fn to_sys(self) -> sys::GNCAccountType {
        use AccountType::*;
        match self {
            Bank => sys::ACCT_TYPE_BANK,
            Cash => sys::ACCT_TYPE_CASH,
            Asset => sys::ACCT_TYPE_ASSET,
            Credit => sys::ACCT_TYPE_CREDIT,
            Liability => sys::ACCT_TYPE_LIABILITY,
            Stock => sys::ACCT_TYPE_STOCK,
            Mutual => sys::ACCT_TYPE_MUTUAL,
            Currency => sys::ACCT_TYPE_CURRENCY,
            Income => sys::ACCT_TYPE_INCOME,
            Expense => sys::ACCT_TYPE_EXPENSE,
            Equity => sys::ACCT_TYPE_EQUITY,
            Receivable => sys::ACCT_TYPE_RECEIVABLE,
            Payable => sys::ACCT_TYPE_PAYABLE,
            Root => sys::ACCT_TYPE_ROOT,
            Trading => sys::ACCT_TYPE_TRADING,
        }
    }

    /// Lectura total: cualquier valor desconocido es `None`, nunca UB.
    pub(crate) fn from_sys(t: sys::GNCAccountType) -> Option<Self> {
        use AccountType::*;
        Some(match t {
            sys::ACCT_TYPE_BANK
            | sys::ACCT_TYPE_CHECKING
            | sys::ACCT_TYPE_SAVINGS
            | sys::ACCT_TYPE_MONEYMRKT => Bank,
            sys::ACCT_TYPE_CASH => Cash,
            sys::ACCT_TYPE_ASSET => Asset,
            sys::ACCT_TYPE_CREDIT | sys::ACCT_TYPE_CREDITLINE => Credit,
            sys::ACCT_TYPE_LIABILITY => Liability,
            sys::ACCT_TYPE_STOCK => Stock,
            sys::ACCT_TYPE_MUTUAL => Mutual,
            sys::ACCT_TYPE_CURRENCY => Currency,
            sys::ACCT_TYPE_INCOME => Income,
            sys::ACCT_TYPE_EXPENSE => Expense,
            sys::ACCT_TYPE_EQUITY => Equity,
            sys::ACCT_TYPE_RECEIVABLE => Receivable,
            sys::ACCT_TYPE_PAYABLE => Payable,
            sys::ACCT_TYPE_ROOT => Root,
            sys::ACCT_TYPE_TRADING => Trading,
            _ => return None,
        })
    }

    /// Nombre canónico de GnuCash ("BANK", "INCOME", …).
    pub fn as_str(self) -> &'static str {
        use AccountType::*;
        match self {
            Bank => "BANK",
            Cash => "CASH",
            Asset => "ASSET",
            Credit => "CREDIT",
            Liability => "LIABILITY",
            Stock => "STOCK",
            Mutual => "MUTUAL",
            Currency => "CURRENCY",
            Income => "INCOME",
            Expense => "EXPENSE",
            Equity => "EQUITY",
            Receivable => "RECEIVABLE",
            Payable => "PAYABLE",
            Root => "ROOT",
            Trading => "TRADING",
        }
    }

    /// Regla de la GUI (ADR 0005, G1): ¿se pueden crear cuentas de este tipo?
    /// Excluye la raíz y `CURRENCY`, que GnuCash declara obsoleto.
    pub fn is_creatable(self) -> bool {
        // SAFETY: función pura.
        unsafe { sys::xaccAccountTypesValid() & (1 << self.to_sys()) != 0 }
    }

    /// Regla de la GUI (ADR 0005, G2): las cuentas de acciones y fondos llevan
    /// un valor; las de trading, cualquier commodity; las demás, una moneda.
    pub fn accepts_commodity(self, is_currency: bool) -> bool {
        match self {
            Self::Trading => true,
            Self::Stock | Self::Mutual => !is_currency,
            _ => is_currency,
        }
    }

    /// Cuentas por cobrar o por pagar.
    pub fn is_ar_ap(self) -> bool {
        matches!(self, Self::Receivable | Self::Payable)
    }

    /// Regla de la GUI: ¿puede `child` colgar de una cuenta de tipo `self`?
    pub fn accepts_child(self, child: AccountType) -> bool {
        // SAFETY: función pura sobre enteros.
        unsafe { sys::xaccAccountTypesCompatible(self.to_sys(), child.to_sys()) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_roundtrip_and_rejects_garbage() {
        let s = "be9b29f7f25a4994bbd3ffae639cd911";
        assert_eq!(s.parse::<Guid>().unwrap().to_string(), s);
        assert!("xyz".parse::<Guid>().is_err());
        assert!("zz9b29f7f25a4994bbd3ffae639cd911".parse::<Guid>().is_err());
    }

    #[test]
    fn date_validation() {
        assert!(Date::new(2024, 2, 29).is_ok());
        assert!(Date::new(2026, 2, 29).is_err());
        assert!(Date::new(2026, 13, 1).is_err());
        assert!(Date::new(1900, 2, 29).is_err());
    }

    #[test]
    fn numeric_exact_conversion_never_rounds() {
        let n = Numeric::new(4550, 100).unwrap();
        assert_eq!(n.exact_in(100), Some(n));
        assert_eq!(Numeric::new(1001, 1000).unwrap().exact_in(100), None);
        assert_eq!(
            Numeric::new(45, 10).unwrap().exact_in(100).unwrap().num(),
            450
        );
        assert!(Numeric::new(1, 0).is_err());
    }
}
