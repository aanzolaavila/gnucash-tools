//! Genera los bindings de libgnucash con bindgen y configura el enlazado.
//!
//! `GNUCASH_PREFIX` apunta a la instalación de libgnucash (por defecto
//! `/opt/gnucash`, como en docker/Dockerfile).
use std::{env, path::PathBuf};

fn main() {
    let prefix =
        PathBuf::from(env::var("GNUCASH_PREFIX").unwrap_or_else(|_| "/opt/gnucash".into()));
    println!("cargo:rerun-if-env-changed=GNUCASH_PREFIX");
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=shim");

    // gobject: GValue, para leer y escribir slots KVP. Incluye a glib-2.0.
    let glib = pkg_config::Config::new()
        .atleast_version("2.56")
        .probe("gobject-2.0")
        .expect("gobject-2.0 no encontrado (pkg-config)");

    let lib = prefix.join("lib");
    let pkglib = lib.join("gnucash");
    // `rustc-link-arg` (rpath) no se propaga a los crates que dependen de este,
    // así que en tiempo de ejecución las rutas vienen de LD_LIBRARY_PATH
    // (definido en docker/Dockerfile). Los backends dbi/xml se cargan desde pkglib.
    for dir in [&lib, &pkglib] {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    println!("cargo:rustc-link-lib=dylib=gnc-engine");
    println!("cargo:rustc-link-lib=dylib=gnc-core-utils");
    println!("cargo:rustc-link-lib=dylib=stdc++"); // libgnc-engine es C++ por dentro
    println!("cargo:include={}", prefix.join("include/gnucash").display());

    let mut builder = bindgen::Builder::default()
        .header("wrapper.h")
        .clang_arg(format!("-I{}", prefix.join("include/gnucash").display()))
        // Headers que libgnucash no instala (gnc-lot.h); ver shim/.
        .clang_arg(format!("-I{}/shim", env!("CARGO_MANIFEST_DIR")))
        .clang_args(
            glib.include_paths
                .iter()
                .map(|p| format!("-I{}", p.display())),
        )
        // Solo el API del motor y lo mínimo de glib que necesitamos liberar.
        .allowlist_function("(qof|gnc|xacc|guid|string_to_guid)_?.*")
        .allowlist_function("g_(free|list_free|date_.*)|time64_to_gdate")
        .allowlist_function("g_value_(init|unset|set_string|get_string)")
        .allowlist_type("GValue")
        // Monedas ajenas de una factura (gncInvoiceGetForeignCurrencies).
        .allowlist_function("g_hash_table_(size|unref)")
        // Transacciones programadas y presupuestos (SchedXaction.h, gnc-budget.h).
        .allowlist_function("recurrence.*|g_malloc0|g_list_append|g_value_(set|get)_boxed")
        .allowlist_type("Recurrence|PeriodType|WeekendAdjust|SchedXactions?|SXTmpStateData")
        .allowlist_type(
            "(Qof|Gnc|GNC|gnc_).*|Account|Transaction|Split|SessionOpenMode|PriceSource",
        )
        // Negocios (gncCustomer.h, gncInvoice.h, …): ya cubiertos por los
        // patrones `gnc.*`/`Gnc.*`; los `*Lookup` son `static inline` y no se
        // exportan, el wrapper busca por colección.
        .allowlist_type("GncOwnerType|GncInvoiceType|GncEntryPaymentType|GncDiscountHow")
        .allowlist_var("(GNC|GUID|QOF|ERR|SESSION|ACCT|PRICE|PERIOD|WEEKEND)_.*")
        // Solo enums que van de Rust hacia C. Los que C devuelve (tipo de cuenta,
        // errores del backend) quedan como constantes: un valor fuera del enum
        // sería comportamiento indefinido en Rust.
        .rustified_enum("SessionOpenMode|PriceSource")
        .default_enum_style(bindgen::EnumVariation::Consts)
        .prepend_enum_name(false)
        .derive_debug(true)
        .derive_default(true)
        .layout_tests(false)
        .generate_comments(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));
    if let Ok(target) = env::var("TARGET") {
        builder = builder.clang_arg(format!("--target={target}"));
    }

    let bindings = builder.generate().expect("bindgen falló sobre wrapper.h");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bindings.rs");
    bindings
        .write_to_file(out)
        .expect("no se pudo escribir bindings.rs");
}
