//! Genera los bindings de libgnucash con bindgen y configura el enlazado.
//!
//! `GNUCASH_PREFIX` apunta a la instalación de libgnucash (por defecto
//! `/opt/gnucash`, como en docker/Dockerfile).
use std::{env, path::PathBuf};

fn main() {
    let prefix = PathBuf::from(env::var("GNUCASH_PREFIX").unwrap_or_else(|_| "/opt/gnucash".into()));
    println!("cargo:rerun-if-env-changed=GNUCASH_PREFIX");
    println!("cargo:rerun-if-changed=wrapper.h");

    let glib = pkg_config::Config::new()
        .atleast_version("2.56")
        .probe("glib-2.0")
        .expect("glib-2.0 no encontrado (pkg-config)");

    let lib = prefix.join("lib");
    let pkglib = lib.join("gnucash");
    for dir in [&lib, &pkglib] {
        println!("cargo:rustc-link-search=native={}", dir.display());
        // Los backends (dbi, xml) se cargan en tiempo de ejecución desde aquí.
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
    }
    println!("cargo:rustc-link-lib=dylib=gnc-engine");
    println!("cargo:rustc-link-lib=dylib=gnc-core-utils");
    println!("cargo:rustc-link-lib=dylib=stdc++"); // libgnc-engine es C++ por dentro
    println!("cargo:include={}", prefix.join("include/gnucash").display());

    let mut builder = bindgen::Builder::default()
        .header("wrapper.h")
        .clang_arg(format!("-I{}", prefix.join("include/gnucash").display()))
        .clang_args(glib.include_paths.iter().map(|p| format!("-I{}", p.display())))
        // Solo el API del motor y lo mínimo de glib que necesitamos liberar.
        .allowlist_function("(qof|gnc|xacc|guid|string_to_guid)_?.*")
        .allowlist_function("g_(free|list_free|date_.*)")
        .allowlist_type("(Qof|Gnc|GNC|gnc_).*|Account|Transaction|Split|SessionOpenMode|PriceSource")
        .allowlist_var("(GNC|GUID|QOF|ERR|SESSION|ACCT|PRICE)_.*")
        .rustified_enum("GNCAccountType|SessionOpenMode|QofBackendError|PriceSource")
        .default_enum_style(bindgen::EnumVariation::Consts)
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
    bindings.write_to_file(out).expect("no se pudo escribir bindings.rs");
}
