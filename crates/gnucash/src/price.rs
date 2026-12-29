use gnucash_sys as sys;

use crate::book::{Book, Writable};
use crate::commodity::{Commodity, Currency};
use crate::error::{Error, Result};
use crate::ffi;
use crate::types::{Date, Guid, Numeric};

/// Tipo de cotización, con los valores que GnuCash reconoce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriceType {
    #[default]
    Last,
    Bid,
    Ask,
    Nav,
    Transaction,
    Unknown,
}

impl PriceType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Last => "last",
            Self::Bid => "bid",
            Self::Ask => "ask",
            Self::Nav => "nav",
            Self::Transaction => "transaction",
            Self::Unknown => "unknown",
        }
    }
}

impl std::str::FromStr for PriceType {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "" | "last" => Self::Last,
            "bid" => Self::Bid,
            "ask" => Self::Ask,
            "nav" => Self::Nav,
            "transaction" => Self::Transaction,
            "unknown" => Self::Unknown,
            other => return Err(Error::invalid(format!("unknown price type '{other}'"))),
        })
    }
}

/// Precio nuevo: `1 commodity = value currency` en `date`.
#[derive(Debug, Clone)]
pub struct NewPrice<'b> {
    pub commodity: Commodity<'b>,
    pub currency: Currency<'b>,
    pub date: Date,
    pub value: Numeric,
    pub price_type: PriceType,
    /// Permite reemplazar el precio que ya haya ese día. La GUI lo pregunta
    /// (ADR 0005, C2); sin esto, un precio existente es un error.
    pub replace_existing: bool,
}

/// Precio ya registrado. Es un DTO con dueño: los `GNCPrice` se cuentan por
/// referencia y aquí se suelta la nuestra antes de devolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceInfo {
    pub guid: Guid,
    pub commodity_namespace: String,
    pub commodity_mnemonic: String,
    pub currency: String,
    pub date: Option<Date>,
    pub value: Numeric,
    pub source: String,
    pub price_type: String,
}

impl<'s> Book<'s, Writable> {
    pub fn add_price(&self, p: NewPrice<'_>) -> Result<PriceInfo> {
        self.require_writable()?;
        if p.commodity == p.currency.commodity() {
            return Err(Error::invalid("commodity and currency must differ"));
        }
        if p.value.is_zero() || p.value.is_negative() {
            return Err(Error::invalid("price value must be > 0"));
        }
        let ty = ffi::cstring("type", p.price_type.as_str())?;
        if !p.replace_existing {
            // SAFETY: libro vivo; la búsqueda devuelve nulo o una referencia
            // nuestra, que se suelta tras copiar los datos.
            let existing = unsafe {
                let old = sys::gnc_pricedb_lookup_day_t64(
                    sys::gnc_pricedb_get_db(self.raw()),
                    p.commodity.raw(),
                    p.currency.commodity().raw(),
                    p.date.to_time64_neutral(),
                );
                (!old.is_null()).then(|| {
                    let guid = Guid::of(old.cast());
                    sys::gnc_price_unref(old);
                    guid
                })
            };
            if let Some(guid) = existing {
                return Err(Error::AlreadyExists(format!(
                    "a price for {} in {} on {} already exists ({guid}); \
                     set replace_existing to replace it",
                    p.commodity.mnemonic(),
                    p.currency.iso_code(),
                    p.date
                )));
            }
        }

        self.before_change()?;
        // SAFETY: libro escribible y vivo; el precio se crea con una referencia
        // propia que se suelta al final con gnc_price_unref.
        unsafe {
            let price = sys::gnc_price_create(self.raw());
            if price.is_null() {
                return Err(Error::Unavailable("gnc_price_create failed".into()));
            }
            sys::gnc_price_begin_edit(price);
            sys::gnc_price_set_commodity(price, p.commodity.raw());
            sys::gnc_price_set_currency(price, p.currency.commodity().raw());
            sys::gnc_price_set_time64(price, p.date.to_time64_neutral());
            sys::gnc_price_set_source(price, sys::PriceSource::PRICE_SOURCE_USER_PRICE);
            sys::gnc_price_set_typestr(price, ty.as_ptr());
            sys::gnc_price_set_value(price, p.value.to_sys());
            sys::gnc_price_commit_edit(price);

            let added = sys::gnc_pricedb_add_price(sys::gnc_pricedb_get_db(self.raw()), price) != 0;
            let info = added.then(|| PriceInfo {
                guid: Guid::of(price.cast()),
                commodity_namespace: p.commodity.namespace(),
                commodity_mnemonic: p.commodity.mnemonic(),
                currency: p.currency.iso_code(),
                date: Date::from_time64(sys::gnc_price_get_time64(price)),
                value: Numeric::from_sys(sys::gnc_price_get_value(price)),
                source: ffi::copy_str(sys::gnc_price_get_source_string(price)),
                price_type: ffi::copy_str(sys::gnc_price_get_typestr(price)),
            });
            sys::gnc_price_unref(price);
            info.ok_or_else(|| {
                Error::precondition(
                    "price rejected by the price database (a price for that day from a \
                     higher-priority source may already exist)",
                )
            })
        }
    }
}
