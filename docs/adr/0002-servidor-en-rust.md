# ADR 0002 — Implementar el servidor en Rust

- **Estado:** aceptado
- **Fecha:** 2026-12-21
- **Modifica:** [ADR 0001](0001-daemon-grpc-sobre-libgnucash.md) (solo el
  lenguaje del daemon; el resto sigue vigente)

## Contexto

El primer servidor se escribió en C++. Queremos que parte de la verificación
de que el programa es correcto la haga el compilador, mediante el sistema de
tipos y las garantías de memoria. En C++ las reglas que encontramos solo se
cumplían por disciplina:

- solo un hilo puede tocar el motor;
- toda edición termina en `CommitEdit` o se revierte;
- no se usan punteros a objetos que ya se destruyeron;
- la memoria que devuelve glib se libera.

## Decisión

Reescribir el daemon en Rust como un workspace de Cargo con tres crates:

| Crate | Rol | `unsafe` |
|---|---|---|
| `gnucash-sys` | FFI cruda generada con bindgen sobre los `.h` de libgnucash | sí (generado) |
| `gnucash` | Wrapper seguro. Todo el `unsafe` escrito a mano vive aquí y se audita | sí, encapsulado |
| `gnucash-server` | Servidor gRPC (tonic) sobre el mismo `.proto` | `#![forbid(unsafe_code)]` |

### Invariantes del motor que pasan a ser tipos

| Invariante de GnuCash | Cómo lo garantiza Rust |
|---|---|
| Un solo hilo toca el motor | Los objetos del motor son `!Send`/`!Sync`. `Engine::run` solo acepta closures `Send + 'static` que devuelven DTOs `Send` |
| Un objeto no vive más que su libro | `Account<'book>` y `Transaction<'book>` llevan el lifetime del libro |
| No usar objetos ya destruidos | Las operaciones destructivas piden `&mut Book`, así que no puede quedar otro handle vivo |
| Toda edición termina en commit o rollback | Guardas RAII: si no se llama `commit()`, el `Drop` revierte |
| Solo se escriben transacciones cuadradas | Typestate `TxBuilder<Unbalanced>` → `balance()?` → `TxBuilder<Balanced>`; solo este último tiene `commit()` |
| No hay splits en cuentas placeholder | `PostableAccount: TryFrom<Account>` |
| Los montos respetan la fracción del commodity | `Amount` se construye con una conversión que puede fallar y nunca redondea |
| No se escribe en una sesión de solo lectura | `Session<ReadOnly>` / `Session<Writable>` |
| La memoria de glib se libera | Envoltorios con `Drop` (`GString`, `GList`) |
| Un panic no cruza la frontera FFI | `panic = "abort"` en los perfiles |

### Detalles de la FFI (descubiertos en los headers de 5.14)

- Algunas funciones son `static inline`, como `gnc_numeric_create` y
  `gnc_numeric_zero`. Se reimplementan en Rust, porque son triviales, o se
  generan con `wrap_static_fns`.
- Algunas son macros, como `xaccAccountGetGUID`. Se usa la función real que
  hay detrás (`qof_entity_get_guid`).
- `gnc_version` está en core-utils, cuyos headers no se instalan, así que se
  declara a mano.
- `libgnc-engine` es C++ por dentro, así que hay que enlazar `libstdc++`.

## Verificación

- Tests de integración contra libros SQLite reales, en Docker, con
  `cargo nextest`, que corre cada test en su propio proceso. Esto encaja con
  el estado global de GnuCash.
- ASan (nightly, `-Zsanitizer=address`) sobre los tests del wrapper. Miri no
  sirve porque no ejecuta FFI. Se corre con `scripts/asan.sh`:
  - el runtime intercepta `malloc`/`free` de todo el proceso, así que cubre la
    memoria de GnuCash y glib que maneja el wrapper;
  - `detect_leaks=0`, porque el motor no libera su estado global al salir;
  - un canario (un use-after-free deliberado) tiene que detectarse antes de los
    tests, y se comprueba que los binarios de test llevan `__asan_init`;
  - `std` queda sin instrumentar, porque `-Zbuild-std` choca con
    `panic = "abort"`.
- `cargo geiger` para comprobar que el `unsafe` no sale de `gnucash` y
  `gnucash-sys`. `scripts/geiger.sh` falla si otro crate del proyecto tiene
  `unsafe` o si `gnucash-server` deja de declarar `#![forbid(unsafe_code)]`;
  el `unsafe` de las dependencias externas solo se reporta. geiger no analiza
  los bindings que `gnucash-sys` incluye desde `OUT_DIR`, así que ahí reporta 0;
  esos son código generado por bindgen.
- Paridad: `examples/python/smoke_test.py` debe dar los mismos resultados
  contra el servidor Rust que contra el de C++.

## Consecuencias

- **+** Los errores de concurrencia, de ciclo de vida y de ciclo de edición
  se detectan al compilar.
- **+** El `unsafe` queda en un solo crate, pequeño y auditable.
- **−** Hay que escribir y mantener a mano el wrapper sobre cada parte del API
  en C que se use.
- **−** El build necesita libclang para bindgen.
- El servidor C++ se eliminó una vez verificada la paridad (está en el historial
  de git, commit `a259080`).
