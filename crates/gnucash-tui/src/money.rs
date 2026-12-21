//! Formato y lectura de importes (`Numeric`) y fechas (`Date`).
use crate::pb::{Date, Numeric};

/// Formatea un racional como decimal con separador de miles: `-1,234.50`.
///
/// Si el denominador no es potencia de 10 se redondea a dos decimales.
pub fn format_numeric(n: &Numeric) -> String {
    let denom = if n.denom <= 0 { 1 } else { n.denom };
    let (mut num, mut scale) = (i128::from(n.num), 0u32);
    let mut d = i128::from(denom);
    while d % 10 == 0 && d > 1 {
        d /= 10;
        scale += 1;
    }
    if d != 1 {
        // Redondeo a 2 decimales, mitad lejos de cero.
        let scaled = num * 100;
        let half = d / 2;
        num = if scaled >= 0 {
            (scaled + half) / d
        } else {
            (scaled - half) / d
        };
        scale = 2;
    }
    if scale < 2 {
        num *= 10i128.pow(2 - scale);
        scale = 2;
    }
    let neg = num < 0;
    let digits = num.unsigned_abs().to_string();
    let scale = scale as usize;
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let (int, frac) = digits.split_at(digits.len() - scale);
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}{grouped}.{frac}", if neg { "-" } else { "" })
}

/// Formatea en blanco si el importe es cero (columnas del registro).
pub fn format_nonzero(n: &Numeric) -> String {
    if n.num == 0 {
        String::new()
    } else {
        format_numeric(n)
    }
}

pub fn is_negative(n: &Numeric) -> bool {
    (n.num < 0) != (n.denom < 0)
}

pub fn negate(n: &Numeric) -> Numeric {
    Numeric {
        num: -n.num,
        denom: n.denom,
    }
}

/// Lee un importe decimal (`1234.5`, `1,234.50`, `-3`) como racional exacto.
pub fn parse_amount(s: &str) -> Result<Numeric, String> {
    let t: String = s.trim().chars().filter(|c| *c != ',').collect();
    if t.is_empty() {
        return Ok(Numeric { num: 0, denom: 100 });
    }
    let (neg, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.as_str()),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let ok = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !ok(int) || !ok(frac) || frac.len() > 9 {
        return Err(format!("importe inválido: {s:?}"));
    }
    let scale = frac.len().max(2) as u32;
    let denom = 10i64.pow(scale);
    let int: i64 = if int.is_empty() {
        0
    } else {
        int.parse().map_err(|_| format!("importe inválido: {s:?}"))?
    };
    let frac_val: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse::<i64>().unwrap_or(0) * 10i64.pow(scale - frac.len() as u32)
    };
    let num = int
        .checked_mul(denom)
        .and_then(|v| v.checked_add(frac_val))
        .ok_or_else(|| format!("importe demasiado grande: {s:?}"))?;
    Ok(Numeric {
        num: if neg { -num } else { num },
        denom,
    })
}

/// Resta `a - b` de dos racionales con el mismo denominador o con
/// denominadores potencia de 10 (los que produce [`parse_amount`]).
pub fn sub(a: &Numeric, b: &Numeric) -> Numeric {
    let denom = a.denom.max(b.denom);
    let scale = |n: &Numeric| n.num * (denom / n.denom);
    Numeric {
        num: scale(a) - scale(b),
        denom,
    }
}

pub fn format_date(d: Option<&Date>) -> String {
    match d {
        Some(d) => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
        None => String::new(),
    }
}

/// Lee `AAAA-MM-DD`.
pub fn parse_date(s: &str) -> Result<Date, String> {
    let err = || format!("fecha inválida (AAAA-MM-DD): {s:?}");
    let mut it = s.trim().splitn(3, '-');
    let mut next = || -> Result<i32, String> {
        it.next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(err)
    };
    let (year, month, day) = (next()?, next()?, next()?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(err());
    }
    Ok(Date { year, month, day })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(num: i64, denom: i64) -> Numeric {
        Numeric { num, denom }
    }

    #[test]
    fn formato() {
        assert_eq!(format_numeric(&n(123456, 100)), "1,234.56");
        assert_eq!(format_numeric(&n(-5, 1)), "-5.00");
        assert_eq!(format_numeric(&n(1, 3)), "0.33");
        assert_eq!(format_numeric(&n(5, 1000)), "0.005");
        assert_eq!(format_numeric(&n(0, 1)), "0.00");
        assert_eq!(format_nonzero(&n(0, 100)), "");
    }

    #[test]
    fn lectura() {
        assert_eq!(parse_amount("1,234.5").unwrap(), n(123450, 100));
        assert_eq!(parse_amount("-3").unwrap(), n(-300, 100));
        assert_eq!(parse_amount(".125").unwrap(), n(125, 1000));
        assert!(parse_amount("1.2.3").is_err());
        assert!(parse_amount("abc").is_err());
        assert_eq!(sub(&n(100, 100), &n(5, 1000)), n(995, 1000));
        assert_eq!(parse_date("2026-12-21").unwrap().month, 12);
        assert!(parse_date("2026-13-01").is_err());
    }
}
