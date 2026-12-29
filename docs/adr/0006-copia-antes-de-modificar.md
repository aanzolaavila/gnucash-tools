# ADR 0006 — Copiar el libro antes de modificarlo

- **Estado:** aceptado
- **Fecha:** 2026-12-29
- **Complementa:** [ADR 0001](0001-daemon-grpc-sobre-libgnucash.md)

## Contexto

En SQLite cada cambio se escribe directo en el archivo y GnuCash no guarda el
estado anterior (en XML sí hace una copia en cada guardado). Un error de una
integración que cumpla todas las validaciones no se podía deshacer.

## Decisión

Cada vez que el servidor abre el libro, la primera operación que lo va a
modificar lo copia antes a su misma carpeta:

    book.gnucash  →  book-20261229-010136.gnucash     (date +%Y%m%d-%H%M%S)

- **Solo si hay una modificación.** La copia se hace después de validar y justo
  antes de tocar el motor. Abrir, consultar, una petición rechazada o repetir
  una clave de idempotencia no crean nada.
- **Una por apertura.** En `persistent`, una por arranque del servidor. En
  `per-request` cada RPC abre el libro, así que hay una por cada escritura.
- **Sin copia no hay cambio.** Si falla (disco lleno, carpeta sin permiso), la
  operación termina en `FAILED_PRECONDITION` sin modificar el libro, y la
  siguiente lo vuelve a intentar.
- **Nunca se sobrescribe una copia:** si ya hay una de ese segundo, se agrega
  `-2`, `-3`… Se escribe como `.tmp` y se renombra al terminar.
- **SQLite se copia con su API de respaldo**, y a la copia se le quita el lock
  de la sesión (`gnclock`) para que abra directamente.
- Un libro que el servidor acaba de crear no se copia: no hay estado anterior.

## Consecuencias

- **+** Se puede volver al estado previo a cada sesión de cambios.
- **−** **Las copias no se borran solas.** En `per-request` con muchas
  escrituras ocupan espacio rápido, y cada escritura paga una copia.
- **−** En `persistent`, la copia no cubre los cambios intermedios: restaurarla
  descarta todo lo escrito desde que arrancó el servidor.
- **−** MySQL y Postgres no se copian: no hay archivo. Usa sus herramientas.
- La hora es la del proceso. La imagen corre en UTC salvo que se defina `TZ`.
- El crate `gnucash` depende de `rusqlite`, enlazado al mismo `libsqlite3` que
  usa el driver de libdbi.
- Toda operación nueva que modifique el libro debe llamar a
  `Book::before_change`; `tests/backup.rs` las recorre una por una.
