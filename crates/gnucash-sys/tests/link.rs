//! Verifica que libgnucash enlaza y que los símbolos clave fueron generados.
use std::ffi::CStr;

#[test]
fn links_against_gnucash_5_14() {
    // SAFETY: gnc_version devuelve un puntero a una cadena estática.
    let v = unsafe { CStr::from_ptr(gnucash_sys::gnc_version()) };
    assert!(v.to_str().unwrap().starts_with("5.14"), "versión: {v:?}");
}

#[test]
fn key_symbols_are_generated() {
    // Solo referenciarlos obliga a que existan en los bindings.
    let _ = gnucash_sys::qof_session_new as unsafe extern "C" fn(_) -> _;
    let _ = gnucash_sys::xaccTransCommitEdit as unsafe extern "C" fn(_);
    let _ = gnucash_sys::xaccSplitSetValue as unsafe extern "C" fn(_, _);
    let _ = gnucash_sys::gnc_pricedb_add_price as unsafe extern "C" fn(_, _) -> _;
    let _ = gnucash_sys::SessionOpenMode::SESSION_NORMAL_OPEN;
    let _ = gnucash_sys::QofBackendError::ERR_BACKEND_LOCKED;
    let _ = gnucash_sys::GNCAccountType::ACCT_TYPE_BANK;
    assert_eq!(gnucash_sys::gnc_numeric_new(1234, 100).denom, 100);
}
