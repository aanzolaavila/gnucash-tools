# ADR 0001 — Daemon gRPC fuera de proceso sobre `libgnucash`

- **Estado:** aceptado; el lenguaje del daemon (C++) fue reemplazado por Rust en el
  [ADR 0002](0002-servidor-en-rust.md)
- **Fecha:** 2026-12-20
- **Versión de GnuCash fijada:** 5.14 (la misma que `Gnucash.app` local)

## Contexto

Queremos integrar sistemas externos con libros de GnuCash desde cualquier
lenguaje, **usando el motor original de GnuCash** (`libgnucash`) para que se
apliquen sus reglas, en vez de escribir directamente en la base SQLite.

Restricciones del motor que condicionan el diseño:

1. **No es thread-safe y tiene estado global** (`qof_init`, registro de
   objetos, eventos). En la práctica: un proceso, un libro, un hilo.
2. **No hay transacciones atómicas entre objetos.** En backends SQL cada
   `CommitEdit` se escribe inmediatamente.
3. **Muchas reglas viven en la GUI**, no en el motor (no usar cuentas
   placeholder, umbral de solo lectura, avisos sobre splits conciliados). El
   motor solo hace *scrub* (p. ej. manda la diferencia a `Imbalance-XXX`).
4. **No es multiusuario:** el libro se bloquea (`.LCK` o tabla `gnclock`) y la
   GUI no ve cambios externos hasta reabrir.
5. Los headers de `core-utils` y `app-utils` no se instalan; solo los del
   `engine` (`include/gnucash`).

## Decisión

Un **daemon en C++** (`gnucash-engine-server`) que enlaza `libgnc-engine`
(compilada desde fuente con `-DWITH_GNUCASH=OFF`, sin GUI) y expone un API
**gRPC** definido en `proto/gnucash/v1/*.proto`. Los clientes de cualquier
lenguaje se generan a partir del `.proto`.

```
clientes (Python, Go, TS…) ──gRPC──▶ gnucash-engine-server
                                     ├─ capa API   (DTOs ↔ proto, códigos de error)
                                     ├─ casos de uso + validación (reglas de la GUI)
                                     ├─ EngineExecutor (1 hilo dueño de QofSession)
                                     └─ libgnc-engine 5.14 ──▶ .gnucash (SQLite/XML/PG)
```

### Reglas de diseño

- **API por casos de uso, no un espejo 1:1 del API en C.** Cada RPC hace un
  `BeginEdit`/`CommitEdit` completo; los clientes nunca ven punteros ni ciclos
  de edición.
- **Un solo hilo toca el motor.** Los handlers gRPC encolan *closures* en
  `EngineExecutor` y esperan el `future`. La inicialización del motor ocurre en
  ese mismo hilo.
- **Montos racionales:** `Numeric{num, denom}` ↔ `gnc_numeric`. Nunca `float`.
  Si al convertir a la fracción del commodity se pierde precisión, la operación
  se rechaza (`GNC_HOW_RND_NEVER`).
- **Validación estricta antes de hacer commit.** Si falla, se hace
  `xaccTransRollbackEdit` / `Destroy` y se devuelve `INVALID_ARGUMENT` o
  `FAILED_PRECONDITION`. Validaciones de la v1:
  - la cuenta existe y no es placeholder;
  - la moneda de la transacción es una moneda ISO;
  - la suma de los `value` es exactamente 0 (no dejamos que el motor cree
    `Imbalance-XXX` en silencio);
  - si el commodity de la cuenta ≠ la moneda de la transacción, `amount` es
    obligatorio;
  - el libro no es de solo lectura y la fecha no cae antes del umbral
    *auto-readonly* (`xaccTransIsReadonlyByPostedDate`).

  La lista completa de condiciones de la GUI está en el
  [ADR 0005](0005-condiciones-de-la-gui.md).
- **Modos de sesión** (`--session-mode`):
  - `persistent`: el daemon abre el libro al arrancar y mantiene el lock. Es el
    modo más rápido, pero la GUI no puede abrir el libro mientras tanto.
  - `per-request`: abre, opera, guarda y cierra en cada RPC. El lock se libera
    entre llamadas, así que se puede usar la GUI cuando el daemon está
    inactivo. Si la GUI tiene el libro abierto, el RPC falla con
    `FAILED_PRECONDITION` (libro bloqueado).
- **Guardado:** en backends SQL los commits ya persisten. En XML se llama
  `qof_session_save` después de cada escritura.
- **Mapa de errores:** validación → `INVALID_ARGUMENT`; entidad inexistente →
  `NOT_FOUND`; lock, solo lectura o periodo cerrado → `FAILED_PRECONDITION`;
  errores del backend → `UNAVAILABLE` o `INTERNAL`.

### Hallazgos de la implementación

- **El separador de cuentas** (`:`) es una preferencia de la GUI. El motor
  solo usa `.` por defecto, así que el daemon llama
  `gnc_set_account_separator` al iniciar (flag `--account-separator`).
- **Crear un libro SQL nuevo:** `qof_session_save` no hace nada si el libro
  está vacío o limpio. En ese caso el backend nunca se engancha al libro y los
  commits posteriores **se pierden sin dar error**. La secuencia correcta es:
  `begin(NEW_STORE)`, crear la cuenta raíz, `qof_book_mark_session_dirty`,
  `save`, y seguir usando esa misma sesión. Cerrarla y reabrirla pierde el
  lock.
- **Verificación cruzada:** un libro escrito por el daemon abre sin problemas
  en `gnucash-cli` 5.14 de macOS, y los saldos del reporte coinciden.

## Alcance

**v1:**

- `GetBookInfo`
- `ListAccounts`, `GetAccount`, `CreateAccount`
- `CreateTransaction`, `GetTransaction`, `DeleteTransaction`
- `AddPrice`

**Después de la v1** (todo implementado, salvo los reportes):

1. Clave de idempotencia por transacción (slot KVP) para reintentos seguros de
   las integraciones.
2. Lotes atómicos (`BatchCreateTransactions`), sin snapshot del archivo (ver
   abajo).
3. Consultas de splits por cuenta y rango de fechas, y saldos a una fecha.
4. Conciliación (`reconcile_state`) y lots.
5. Módulo de negocio: clientes, proveedores, facturas (`gncInvoicePostToAccount`)
   y pagos (`gncOwnerApplyPayment`).
6. Transacciones programadas (`SchedXaction`) y presupuestos.
7. Stream de eventos (`qof_event_register_handler` → `WatchEvents`).
8. ~~Reportes~~: no viables en este diseño (ver abajo).

### Lotes (`BatchCreateTransactions`)

El plan inicial era copiar el archivo SQLite antes de cada lote y restaurarlo
si algo fallaba. Se descartó: cada lote pagaría una copia del libro, habría que
distinguir un lote interrumpido de cambios posteriores válidos antes de
restaurar, y no sirve para Postgres ni MySQL. (La copia del
[ADR 0006](0006-copia-antes-de-modificar.md) es por apertura del libro y no se
restaura sola.) En su lugar:

- **Datos inválidos:** se valida todo el lote antes de escribir; no se crea nada.
- **Fallo del backend a mitad:** se borran, en orden inverso, las transacciones
  que el lote ya había creado.
- **Caída del proceso a mitad:** en backends SQL cada commit persiste de
  inmediato, así que el lote **puede quedar incompleto**. En XML el archivo se
  guarda una sola vez, al final del lote.

Para recuperarse de una caída, cada transacción del lote debe llevar
`idempotency_key`: al reintentar el mismo lote, las ya creadas vuelven con
`replayed = true` y solo se crean las que faltan. Sin claves, reintentar puede
duplicarlas.

### Eventos (`WatchEvents`)

Un handler registrado con `qof_event_register_handler` en el hilo del motor
copia cada evento (`e_type`, GUID y tipo: create, modify, destroy, add y
remove) a un `tokio::sync::broadcast`. `EventService.WatchEvents` los expone
como stream gRPC, con un filtro opcional por tipo de entidad. No hay replay:
un cliente ve solo los eventos posteriores a la apertura del stream. Un
cliente que se atrasa más de 1024 eventos recibe `DATA_LOSS` y debe releer.
Los eventos los genera este proceso: los cambios que otra aplicación haga al
archivo no aparecen. Solo se publican eventos del libro abierto, y no los de
cargarlo y destruirlo (en `per-request`, en cada RPC) ni los de los libros
auxiliares que el motor crea por dentro, p. ej. al publicar una factura.

### Reportes: fuera de alcance

Los reportes de GnuCash son código Scheme que corre sobre Guile y los
*bindings* SWIG del motor. La libgnucash de este daemon se compila sin Guile
y con `WITH_GNUCASH=OFF` (solo `libgnucash`, sin GUI ni `gnucash-cli`), así
que no hay intérprete ni reportes que llamar. Incluir Guile agregaría un
segundo runtime con estado global, más dependencias en la imagen y un
contrato atado a HTML. Alternativas:

- **Calcular en el cliente** con las RPC existentes (`ListAccounts`,
  `GetBalance` a una fecha, `GetAccountRegister`). Cubre balance general,
  estado de resultados y movimientos por cuenta. Es la opción recomendada.
- **`gnucash-cli --report run`** de una instalación completa de GnuCash sobre
  una copia del libro o con el daemon detenido, porque el lock impide abrir el
  libro mientras el daemon lo tiene.
- **RPC de agregados en Rust** (p. ej. totales por tipo de cuenta y periodo),
  si un cálculo en el cliente resulta costoso.

## Consecuencias

- **+** Clientes en cualquier lenguaje, crashes aislados, acceso serializado.
- **+** Las reglas del motor se aplican siempre, y las de la GUI quedan
  centralizadas en un solo lugar.
- **−** Hay que mantener una capa de validación que replique reglas de la GUI.
- **−** El daemon queda atado a una versión de GnuCash. Actualizarla exige
  recompilar y volver a probar; una versión más nueva puede activar *features*
  en el libro que una GUI más vieja no sabe abrir.
- **−** En macOS el build se hace en Docker (Linux arm64), porque `Gnucash.app`
  no trae headers. El daemon accede al libro montado como volumen.
