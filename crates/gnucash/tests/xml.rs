//! Libros XML.
mod common;

use common::*;
use gnucash::*;

/// Hallazgo: el backend XML nombra la copia de respaldo con resolución de
/// segundos, así que dos `save` en el mismo segundo fallaban con
/// ERR_FILEIO_BACKUP_ERROR. El wrapper reintenta en el segundo siguiente.
#[test]
fn two_saves_in_the_same_second_both_persist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.gnucash");
    let mut cfg = EngineConfig::new(format!("xml://{}", path.display()));
    cfg.create_if_missing = true;
    // per-request: cada lectura recarga el libro desde el archivo.
    cfg.mode = SessionMode::PerRequest;
    let engine = Engine::start(cfg).unwrap();
    seed(&engine); // primer save
    for cents in [100, 200] {
        let r =
            engine.run(move |ctx| ctx.write(|b| post(b, "Activos:Banco", "Gastos:Comida", cents)));
        assert!(r.is_ok(), "{r:?}");
    }
    let banco = engine
        .run(|ctx| {
            ctx.read(|b| {
                Ok(b.account(&AccountRef::FullName("Activos:Banco".into()))?
                    .balance())
            })
        })
        .unwrap();
    assert_eq!(
        banco,
        n(-300, 100),
        "ambas transacciones están en el archivo"
    );
}
