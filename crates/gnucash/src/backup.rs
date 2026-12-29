//! Copia del libro antes de modificarlo (ADR 0006).
//!
//! Cada vez que se abre el libro, la primera operación que lo va a modificar
//! crea antes `<libro>-<AAAAMMDD-HHMMSS>.<ext>` en su misma carpeta. Abrir,
//! consultar o recibir una petición inválida no crea nada.
use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gnucash_sys as sys;
use rusqlite::{Connection, OpenFlags, backup::Backup};

use crate::error::{Error, Result};
use crate::ffi;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Store {
    Sqlite(PathBuf),
    File(PathBuf),
    /// MySQL o Postgres: no hay archivo que copiar.
    Remote,
}

impl Store {
    fn from_uri(uri: &str) -> Self {
        match uri.split_once("://") {
            Some(("sqlite3", p)) => Self::Sqlite(p.into()),
            Some(("xml" | "file", p)) => Self::File(p.into()),
            Some(_) => Self::Remote,
            None => Self::File(uri.into()),
        }
    }
}

/// Copia pendiente de la sesión abierta.
#[derive(Debug)]
pub(crate) struct SessionBackup {
    store: Store,
    pending: Cell<bool>,
}

impl SessionBackup {
    pub(crate) fn new(uri: &str) -> Self {
        Self {
            store: Store::from_uri(uri),
            pending: Cell::new(false),
        }
    }

    /// Llamar al abrir el libro. Uno recién creado no tiene estado anterior.
    pub(crate) fn arm(&self, existing_book: bool) {
        self.pending
            .set(existing_book && self.store != Store::Remote);
    }

    /// Copia el libro si es la primera modificación desde que se abrió. Si la
    /// copia falla queda pendiente y la modificación no debe hacerse.
    pub(crate) fn before_change(&self) -> Result<()> {
        if !self.pending.get() {
            return Ok(());
        }
        let to = self.create().map_err(|e| {
            Error::precondition(format!(
                "cannot back up the book, so nothing was changed: {e}"
            ))
        })?;
        self.pending.set(false);
        tracing::info!(backup = %to.display(), "book backed up before the first change");
        Ok(())
    }

    fn create(&self) -> std::result::Result<PathBuf, Box<dyn std::error::Error>> {
        let (Store::Sqlite(book) | Store::File(book)) = &self.store else {
            return Err("the book is not a local file".into());
        };
        let to = free_name(book, &timestamp())?;
        // Se escribe con otro nombre: una copia a medias nunca parece buena.
        let mut tmp = OsString::from(&to);
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let copied = self.copy(book, &tmp).and_then(|()| {
            fs::set_permissions(&tmp, fs::metadata(book)?.permissions())?;
            fs::File::open(&tmp)?.sync_all()?;
            Ok(fs::rename(&tmp, &to)?)
        });
        if let Err(e) = copied {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(to)
    }

    fn copy(&self, book: &Path, tmp: &Path) -> std::result::Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.store, Store::Sqlite(_)) {
            fs::copy(book, tmp)?;
            return Ok(());
        }
        // Un resto de una caída anterior no debe mezclarse con la copia.
        if tmp.exists() {
            fs::remove_file(tmp)?;
        }
        let from = Connection::open_with_flags(book, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut copy = Connection::open(tmp)?;
        Backup::new(&from, &mut copy)?.run_to_completion(1024, Duration::from_millis(50), None)?;
        // Esta sesión tiene el lock: sin borrarlo, la copia abriría bloqueada.
        copy.execute("DELETE FROM gnclock", [])?;
        copy.close().map_err(|(_, e)| e)?;
        Ok(())
    }
}

/// Fecha y hora local como `date +%Y%m%d-%H%M%S`.
fn timestamp() -> String {
    // SAFETY: devuelve una cadena nueva (g_free) con formato AAAAMMDDhhmmss.
    let mut t = unsafe { ffi::GString::from_raw(sys::gnc_date_timestamp()) }.to_string_lossy();
    if t.is_char_boundary(8) {
        t.insert(8, '-');
    }
    t
}

/// `<libro>-<fecha>.<ext>`, con `-2`, `-3`… si ya hay una copia de ese segundo:
/// nunca se sobrescribe una copia.
fn free_name(book: &Path, stamp: &str) -> std::io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let mut name = book.file_stem().unwrap_or_default().to_owned();
        name.push(format!("-{stamp}"));
        if n > 1 {
            name.push(format!("-{n}"));
        }
        if let Some(ext) = book.extension() {
            name.push(".");
            name.push(ext);
        }
        let path = book.with_file_name(name);
        if !path.try_exists()? {
            return Ok(path);
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_files_are_backed_up() {
        let sqlite = Store::from_uri("sqlite3:///data/book.gnucash");
        assert_eq!(sqlite, Store::Sqlite("/data/book.gnucash".into()));
        let file = Store::File("/data/book.gnucash".into());
        assert_eq!(Store::from_uri("xml:///data/book.gnucash"), file);
        assert_eq!(Store::from_uri("/data/book.gnucash"), file);
        assert_eq!(Store::from_uri("postgres://u:p@h/db"), Store::Remote);
        assert_eq!(Store::from_uri("mysql://u:p@h/db"), Store::Remote);
    }

    #[test]
    fn a_backup_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("mi.libro.gnucash");
        for expected in [
            "mi.libro-20261229-010136.gnucash",
            "mi.libro-20261229-010136-2.gnucash",
            "mi.libro-20261229-010136-3.gnucash",
        ] {
            let path = free_name(&book, "20261229-010136").unwrap();
            assert_eq!(path, dir.path().join(expected));
            fs::write(path, "").unwrap();
        }
    }
}
