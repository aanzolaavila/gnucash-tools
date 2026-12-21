//! Bindings FFI crudos sobre libgnucash 5.14, generados por bindgen.
//!
//! Todo aquí es `unsafe` y sin garantías: úsese a través del crate `gnucash`.
//! Las funciones `static inline` de los headers (p. ej. `gnc_numeric_create`)
//! no se generan; se reimplementan aquí cuando son triviales.
#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case)]
#![allow(clippy::all, missing_debug_implementations)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

/// Equivalente a `gnc_numeric_create` (static inline en gnc-numeric.h).
#[inline]
pub const fn gnc_numeric_new(num: i64, denom: i64) -> gnc_numeric {
    gnc_numeric { num, denom }
}
