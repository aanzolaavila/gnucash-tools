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

/// Tipo fundamental `G_TYPE_STRING` de GObject: `G_TYPE_MAKE_FUNDAMENTAL(16)`,
/// es decir `16 << G_TYPE_FUNDAMENTAL_SHIFT` (2). Es parte del ABI estable de
/// GObject; bindgen no puede evaluar la macro.
const G_TYPE_STRING: sys::GType = 16 << 2;

/// `GValue` con dueño: se libera con `g_value_unset` al soltarse.
pub(crate) struct GValue(sys::GValue);

impl GValue {
    /// Valor vacío (sin tipo), listo para que `qof_instance_get_kvp` lo llene.
    pub(crate) fn empty() -> Self {
        Self(sys::GValue::default())
    }

    /// Valor de tipo cadena con una copia de `s`.
    pub(crate) fn string(s: &CStr) -> Self {
        let mut v = Self::empty();
        // SAFETY: valor recién creado sin tipo; g_value_set_string copia `s`.
        unsafe {
            sys::g_value_init(&mut v.0, G_TYPE_STRING);
            sys::g_value_set_string(&mut v.0, s.as_ptr());
        }
        v
    }

    pub(crate) fn as_ptr(&self) -> *const sys::GValue {
        &self.0
    }
    pub(crate) fn as_mut_ptr(&mut self) -> *mut sys::GValue {
        &mut self.0
    }

    /// La cadena, si el valor es de tipo cadena.
    pub(crate) fn get_string(&self) -> Option<String> {
        if self.0.g_type != G_TYPE_STRING {
            return None;
        }
        // SAFETY: el valor es de tipo cadena; la cadena se copia.
        Some(unsafe { copy_str(sys::g_value_get_string(&self.0)) })
    }
}

impl Drop for GValue {
    fn drop(&mut self) {
        if self.0.g_type != 0 {
            // SAFETY: valor inicializado; se libera una sola vez.
            unsafe { sys::g_value_unset(&mut self.0) }
        }
    }
}

/// Instancias de una colección del libro (`GNC_ID_TRANS`, …), en el orden de
/// la tabla hash del motor.
///
/// # Safety
/// `book` debe ser un libro vivo en este hilo; los punteros devueltos valen
/// mientras no se modifique la colección.
pub(crate) unsafe fn collection(book: *mut sys::QofBook, id: &CStr) -> Vec<*mut sys::QofInstance> {
    unsafe extern "C" fn push(inst: *mut sys::QofInstance, data: *mut c_void) {
        // SAFETY: `data` es el `Vec` de abajo, vivo durante el foreach.
        unsafe { (*data.cast::<Vec<*mut sys::QofInstance>>()).push(inst) }
    }
    let mut out: Vec<*mut sys::QofInstance> = Vec::new();
    // SAFETY: libro vivo (contrato); el callback solo agrega al Vec.
    unsafe {
        let col = sys::qof_book_get_collection(book, id.as_ptr());
        sys::qof_collection_foreach(col, Some(push), (&mut out as *mut Vec<_>).cast());
    }
    out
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
