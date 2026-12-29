//! Formatos de los datos en MCP, los mismos de `gncctl`: importes como string
//! exacto, fechas `YYYY-MM-DD`, cuentas por GUID o nombre completo y enums con
//! nombre corto en minúsculas.
use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{Error as _, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::pb;

/// Lee un decimal (`12.34`, `-0.5`) o un racional (`1234/100`). Nunca pasa por
/// float.
pub fn parse_numeric(s: &str) -> Result<pb::Numeric, String> {
    let s = s.trim();
    let invalid = || format!("número inválido {s:?} (use \"12.34\" o \"1234/100\")");
    let range = || format!("número fuera de rango {s:?}");
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let (negative, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    // Se lee como i128 para que -2^63 quepa antes de aplicar el signo.
    let int = |p: &str| p.parse::<i128>().map_err(|_| range());
    let (num, denom) = if let Some((num, denom)) = body.split_once('/') {
        if !digits(num) || !digits(denom) {
            return Err(invalid());
        }
        let denom = int(denom)?;
        if denom == 0 {
            return Err(format!(
                "número inválido {s:?}: el denominador debe ser > 0"
            ));
        }
        (int(num)?, denom)
    } else {
        let (whole, frac) = match body.split_once('.') {
            Some((_, "")) => return Err(invalid()),
            Some(parts) => parts,
            None => (body, ""),
        };
        if !digits(whole) || !(frac.is_empty() || digits(frac)) {
            return Err(invalid());
        }
        let scale = u32::try_from(frac.len()).map_err(|_| range())?;
        let denom = 10i128.checked_pow(scale).ok_or_else(range)?;
        (int(&format!("{whole}{frac}"))?, denom)
    };
    Ok(pb::Numeric {
        num: i64::try_from(if negative { -num } else { num }).map_err(|_| range())?,
        denom: i64::try_from(denom).map_err(|_| range())?,
    })
}

/// Decimal exacto si el denominador es potencia de 10; si no, `num/denom`.
pub fn format_numeric(n: &pb::Numeric) -> String {
    let mut digits = 0;
    let mut d = n.denom;
    while d > 1 && d % 10 == 0 {
        d /= 10;
        digits += 1;
    }
    if d != 1 {
        return format!("{}/{}", n.num, n.denom);
    }
    let sign = if n.num < 0 { "-" } else { "" };
    let abs = format!("{:0>width$}", n.num.unsigned_abs(), width = digits + 1);
    let (whole, frac) = abs.split_at(abs.len() - digits);
    if digits == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{frac}")
    }
}

/// Lee `YYYY-MM-DD` y exige que el día exista.
pub fn parse_date(s: &str) -> Result<pb::Date, String> {
    let invalid = || format!("fecha inválida {s:?} (use YYYY-MM-DD)");
    let parts: Vec<&str> = s.split('-').collect();
    let [y, m, d] = parts[..] else {
        return Err(invalid());
    };
    let field = |p: &str, len: usize| {
        if p.len() == len && p.bytes().all(|b| b.is_ascii_digit()) {
            p.parse::<i32>().map_err(|_| invalid())
        } else {
            Err(invalid())
        }
    };
    let (year, month, day) = (field(y, 4)?, field(m, 2)?, field(d, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(invalid()),
    };
    if !(1..=days).contains(&day) {
        return Err(invalid());
    }
    Ok(pb::Date { year, month, day })
}

pub fn format_date(d: &pb::Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
}

/// 32 dígitos hexadecimales son un GUID; lo demás, el nombre completo.
pub fn parse_account(s: &str) -> Result<pb::AccountRef, String> {
    use pb::account_ref::Ref;
    if s.is_empty() {
        return Err("la cuenta no puede ser un string vacío".into());
    }
    let is_guid = s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    Ok(pb::AccountRef {
        r#ref: Some(if is_guid {
            Ref::Guid(s.to_ascii_lowercase())
        } else {
            Ref::FullName(s.to_owned())
        }),
    })
}

const CURRENCY: &str = "CURRENCY";

/// `USD` es una moneda; `NASDAQ:AAPL`, un commodity de otro namespace.
pub fn parse_commodity(s: &str) -> Result<pb::CommodityRef, String> {
    let (namespace, mnemonic) = s.split_once(':').unwrap_or((CURRENCY, s));
    if namespace.is_empty() || mnemonic.is_empty() {
        return Err(format!(
            "commodity inválido {s:?} (use \"USD\" o \"NASDAQ:AAPL\")"
        ));
    }
    Ok(pb::CommodityRef {
        namespace: namespace.into(),
        mnemonic: mnemonic.into(),
    })
}

pub fn format_commodity(c: &pb::CommodityRef) -> String {
    if c.namespace == CURRENCY {
        c.mnemonic.clone()
    } else {
        format!("{}:{}", c.namespace, c.mnemonic)
    }
}

fn parse_key(s: &str) -> Result<String, String> {
    // Vacía significa "sin clave" en el contrato: aceptarla anularía la regla.
    if s.trim().is_empty() {
        return Err("idempotency_key no puede estar vacía".into());
    }
    Ok(s.to_owned())
}

/// Visita solo strings: un número JSON pudo pasar por float y se rechaza.
struct Text<T> {
    expected: &'static str,
    parse: fn(&str) -> Result<T, String>,
}

impl<T> Visitor<'_> for Text<T> {
    type Value = T;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.expected)
    }
    fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<T, E> {
        (self.parse)(s).map_err(E::custom)
    }
}

/// Tipo de MCP que viaja como string y envuelve un mensaje del contrato.
macro_rules! text_type {
    ($(#[$doc:meta])* $name:ident($inner:ty), $expected:literal, $parse:expr, $format:expr, $schema:tt) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name(pub $inner);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                d.deserialize_str(Text { expected: $expected, parse: $parse }).map(Self)
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let format: fn(&$inner) -> String = $format;
                s.serialize_str(&format(&self.0))
            }
        }
        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!($schema)
            }
        }
        impl From<$inner> for $name {
            fn from(v: $inner) -> Self {
                Self(v)
            }
        }
        impl From<$name> for $inner {
            fn from(v: $name) -> Self {
                v.0
            }
        }
    };
}

text_type!(
    /// Número racional exacto.
    Amount(pb::Numeric),
    "un string con un número exacto, como \"12.34\" o \"1234/100\" (no un número JSON)",
    parse_numeric,
    format_numeric,
    {
        "type": "string",
        "pattern": "^[+-]?([0-9]+(\\.[0-9]+)?|[0-9]+/[0-9]+)$",
        "description": "Número exacto como string: \"12.34\" o \"1234/100\"."
    }
);
text_type!(
    /// Fecha calendario.
    Day(pb::Date),
    "un string con una fecha YYYY-MM-DD",
    parse_date,
    format_date,
    {
        "type": "string",
        "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$",
        "description": "Fecha YYYY-MM-DD."
    }
);
text_type!(
    /// Referencia a una cuenta.
    AccountName(pb::AccountRef),
    "un string con el GUID o el nombre completo de una cuenta",
    parse_account,
    |r| match &r.r#ref {
        Some(pb::account_ref::Ref::Guid(s) | pb::account_ref::Ref::FullName(s)) => s.clone(),
        None => String::new(),
    },
    {
        "type": "string",
        "minLength": 1,
        "description": "Cuenta: GUID (32 dígitos hexadecimales) o nombre completo, p. ej. \"Activos:Banco\"."
    }
);
text_type!(
    /// Moneda o acción.
    Commodity(pb::CommodityRef),
    "un string con un commodity, como \"USD\" o \"NASDAQ:AAPL\"",
    parse_commodity,
    format_commodity,
    {
        "type": "string",
        "minLength": 1,
        "description": "Commodity: código ISO 4217 si es una moneda (\"USD\") o \"NAMESPACE:SÍMBOLO\" (\"NASDAQ:AAPL\")."
    }
);
text_type!(
    /// Clave de idempotencia, nunca vacía.
    IdempotencyKey(String),
    "un string no vacío",
    parse_key,
    String::clone,
    {
        "type": "string",
        "minLength": 1,
        "maxLength": 255,
        "description": "Clave única de esta transacción (p. ej. un UUID). Al reintentar la misma operación, reutiliza la misma clave: devuelve la transacción ya creada en vez de duplicarla."
    }
);

/// Enum del contrato que en MCP usa su nombre corto (`ACCOUNT_TYPE_BANK` es
/// `bank`). Los valores salen del `.proto`, no de una lista aparte.
pub trait ProtoEnum: TryFrom<i32> + Copy {
    const PREFIX: &'static str;
    fn proto_name(&self) -> &'static str;
}

macro_rules! proto_enum {
    ($ty:ty, $prefix:literal) => {
        impl ProtoEnum for $ty {
            const PREFIX: &'static str = $prefix;
            fn proto_name(&self) -> &'static str {
                self.as_str_name()
            }
        }
    };
}
proto_enum!(pb::AccountType, "ACCOUNT_TYPE_");
proto_enum!(pb::EventType, "EVENT_TYPE_");
proto_enum!(pb::PeriodType, "PERIOD_TYPE_");
proto_enum!(pb::WeekendAdjust, "WEEKEND_ADJUST_");

const UNSPECIFIED: &str = "unspecified";

/// Nombres cortos en el orden del contrato.
fn short_names<E: ProtoEnum>() -> impl Iterator<Item = (i32, String)> {
    (0..)
        .map_while(|v| E::try_from(v).ok().map(|e| (v, e)))
        .map(|(v, e)| {
            let name = e.proto_name();
            let short = name.strip_prefix(E::PREFIX).unwrap_or(name);
            (v, short.to_ascii_lowercase())
        })
}

/// Valor de un [`ProtoEnum`].
pub struct Short<E> {
    value: i32,
    _enum: PhantomData<fn() -> E>,
}

impl<E> Short<E> {
    pub fn new(value: i32) -> Self {
        Self {
            value,
            _enum: PhantomData,
        }
    }
    pub fn value(&self) -> i32 {
        self.value
    }
}

impl<E: ProtoEnum> fmt::Display for Short<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = short_names::<E>().find(|(v, _)| *v == self.value);
        f.write_str(name.as_ref().map_or(UNSPECIFIED, |(_, n)| n))
    }
}

impl<E: ProtoEnum> fmt::Debug for Short<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl<E: ProtoEnum> Serialize for Short<E> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de, E: ProtoEnum> Deserialize<'de> for Short<E> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let names = || short_names::<E>().filter(|(_, n)| n != UNSPECIFIED);
        match names().find(|(_, n)| n.eq_ignore_ascii_case(&s)) {
            Some((v, _)) => Ok(Self::new(v)),
            None => {
                let valid: Vec<_> = names().map(|(_, n)| n).collect();
                Err(D::Error::custom(format!(
                    "valor inválido {s:?} (válidos: {})",
                    valid.join(", ")
                )))
            }
        }
    }
}

impl<E: ProtoEnum> JsonSchema for Short<E> {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> Cow<'static, str> {
        E::PREFIX.trim_end_matches('_').to_ascii_lowercase().into()
    }
    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        // `unspecified` puede venir del daemon, pero no se acepta como entrada.
        let output = g.contract().is_serialize();
        let names: Vec<_> = short_names::<E>()
            .map(|(_, n)| n)
            .filter(|n| output || n != UNSPECIFIED)
            .collect();
        json_schema!({"type": "string", "enum": names})
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, from_value, json, to_value};

    use super::*;

    fn n(num: i64, denom: i64) -> pb::Numeric {
        pb::Numeric { num, denom }
    }

    // Mismos casos que clients/go/internal/cli/convert_test.go.
    #[test]
    fn lee_numeros_exactos() {
        for (s, want) in [
            ("12.34", n(1234, 100)),
            ("-0.05", n(-5, 100)),
            ("+7", n(7, 1)),
            ("1234/100", n(1234, 100)),
            ("-1/3", n(-1, 3)),
            ("0.000", n(0, 1000)),
            ("9223372036854775807", n(i64::MAX, 1)),
            ("-9223372036854775808", n(i64::MIN, 1)),
        ] {
            assert_eq!(parse_numeric(s), Ok(want), "{s}");
        }
        for s in [
            "",
            "abc",
            "1.2.3",
            "1e5",
            "1/0",
            "1/-2",
            "12,34",
            "99999999999999999999",
            "9223372036854775808",
            "0.0000000000000000001",
            "1.",
            ".5",
            "--1",
            "-",
            "1/",
            "/2",
            "١",
        ] {
            assert!(parse_numeric(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn numeros_ida_y_vuelta() {
        for (v, s) in [
            (n(1234, 100), "12.34"),
            (n(-5, 100), "-0.05"),
            (n(7, 1), "7"),
            (n(0, 100), "0.00"),
            (n(-1, 3), "-1/3"),
            (n(1, 20), "1/20"),
            (n(i64::MIN, 1_000_000), "-9223372036854.775808"),
        ] {
            assert_eq!(format_numeric(&v), s);
            assert_eq!(parse_numeric(s), Ok(v));
        }
    }

    #[test]
    fn rechaza_numeros_json() {
        for v in [json!(12.34), json!(12), json!(null), json!({"num": 1})] {
            let e = from_value::<Amount>(v).unwrap_err().to_string();
            assert!(e.contains("no un número JSON"), "{e}");
        }
        assert_eq!(
            from_value::<Amount>(json!("12.34")).unwrap(),
            Amount(n(1234, 100))
        );
    }

    #[test]
    fn fechas() {
        for s in ["2026-12-15", "2024-02-29", "2000-02-29", "1400-01-01"] {
            assert_eq!(format_date(&parse_date(s).unwrap()), s);
        }
        for s in [
            "",
            "2026-02-30",
            "2026-02-29",
            "1900-02-29",
            "2026-13-01",
            "2026-00-01",
            "2026-1-1",
            "15/12/2026",
            "2026-12-15T00:00",
            "+026-12-15",
        ] {
            assert!(parse_date(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn cuentas_y_commodities() {
        use pb::account_ref::Ref;
        let guid = parse_account("E14A1AC4EE314E55AC7822F528BDD698").unwrap();
        assert_eq!(
            guid.r#ref,
            Some(Ref::Guid("e14a1ac4ee314e55ac7822f528bdd698".into()))
        );
        let name = parse_account("Activos:Banco").unwrap();
        assert_eq!(name.r#ref, Some(Ref::FullName("Activos:Banco".into())));
        assert!(parse_account("").is_err());

        for s in ["USD", "NASDAQ:AAPL"] {
            assert_eq!(format_commodity(&parse_commodity(s).unwrap()), s);
        }
        assert_eq!(parse_commodity("USD").unwrap().namespace, "CURRENCY");
        for s in ["", ":AAPL", "NASDAQ:"] {
            assert!(parse_commodity(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn enums() {
        let bank: Short<pb::AccountType> = from_value(json!("Bank")).unwrap();
        assert_eq!(bank.value(), pb::AccountType::Bank as i32);
        assert_eq!(to_value(&bank).unwrap(), json!("bank"));
        assert!(from_value::<Short<pb::AccountType>>(json!("unspecified")).is_err());
        assert_eq!(
            short_names::<pb::AccountType>().count(),
            16,
            "15 tipos y unspecified"
        );

        let eom: Short<pb::PeriodType> = from_value(json!("end_of_month")).unwrap();
        assert_eq!(eom.value(), pb::PeriodType::EndOfMonth as i32);
        // El valor 0 de WeekendAdjust sí significa algo.
        let none: Short<pb::WeekendAdjust> = from_value(json!("none")).unwrap();
        assert_eq!(none.value(), 0);
        let unknown: Value = to_value(Short::<pb::EventType>::new(99)).unwrap();
        assert_eq!(unknown, json!("unspecified"));
    }

    #[test]
    fn clave_vacia() {
        assert!(from_value::<IdempotencyKey>(json!(" ")).is_err());
        assert!(from_value::<IdempotencyKey>(json!("k")).is_ok());
    }
}
