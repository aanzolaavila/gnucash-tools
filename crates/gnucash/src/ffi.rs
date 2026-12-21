//! Utilidades de bajo nivel para cruzar la frontera FFI: cadenas C y listas
//! de glib con dueño explícito.
use std::ffi::{CStr, CString, c_char, c_void};
use std::marker::PhantomData;

use gnucash_sys as sys;

use crate::error::{Error, Result};

/// Convierte a `CString`, rechazando bytes NUL internos como error de entrada.
pub(crate) fn cstring(field: &str, s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| Error::invalid(format!("{field}: must not contain NUL bytes")))
}

/// Copia una cadena C que pertenece a GnuCash. Siempre se copia: el puntero
/// puede invalidarse con la siguiente edición del objeto.
///
/// # Safety
/// `p` debe ser nulo o apuntar a una cadena C válida durante esta llamada.
pub(crate) unsafe fn copy_str(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: garantizado por el contrato de la función.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// Cadena devuelta por GnuCash que el llamador debe liberar con `g_free`.
pub(crate) struct GString(*mut c_char);

impl GString {
    /// # Safety
    /// `p` debe ser nulo o una cadena asignada por glib cuyo dueño pasa a ser
    /// este valor.
    pub(crate) unsafe fn from_raw(p: *mut c_char) -> Self {
        Self(p)
    }

    pub(crate) fn to_string_lossy(&self) -> String {
        // SAFETY: el puntero es nulo o una cadena válida que nos pertenece.
        unsafe { copy_str(self.0) }
    }
}

impl Drop for GString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: somos dueños del puntero y se libera una sola vez.
            unsafe { sys::g_free(self.0.cast()) }
        }
    }
}

/// `GList` recién asignada cuyo contenedor (no los elementos) debemos liberar.
pub(crate) struct OwnedList(*mut sys::GList);

impl OwnedList {
    /// # Safety
    /// `p` debe ser nulo o una `GList` nueva cuyo dueño pasa a ser este valor.
    pub(crate) unsafe fn from_raw(p: *mut sys::GList) -> Self {
        Self(p)
    }

    pub(crate) fn iter(&self) -> ListIter<'_> {
        // SAFETY: la lista nos pertenece y vive mientras viva `self`.
        unsafe { ListIter::new(self.0) }
    }
}

impl Drop for OwnedList {
    fn drop(&mut self) {
        // SAFETY: somos dueños del contenedor; los datos son de GnuCash.
        unsafe { sys::g_list_free(self.0) }
    }
}

/// Recorre los `data` de una `GList` sin tomar posesión.
pub(crate) struct ListIter<'a> {
    node: *const sys::GList,
    _list: PhantomData<&'a ()>,
}

impl ListIter<'_> {
    /// # Safety
    /// `head` debe ser nulo o una `GList` válida que no se modifique mientras
    /// dure el iterador.
    pub(crate) unsafe fn new(head: *const sys::GList) -> Self {
        Self {
            node: head,
            _list: PhantomData,
        }
    }
}

impl Iterator for ListIter<'_> {
    type Item = *mut c_void;
    fn next(&mut self) -> Option<Self::Item> {
        if self.node.is_null() {
            return None;
        }
        // SAFETY: `node` es un nodo válido según el contrato de `new`.
        let n = unsafe { &*self.node };
        self.node = n.next;
        Some(n.data)
    }
}
