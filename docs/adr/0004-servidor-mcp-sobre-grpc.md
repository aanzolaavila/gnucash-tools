# ADR 0004 — Servidor MCP como cliente del API gRPC

- **Estado:** aceptado
- **Fecha:** 2026-12-28
- **Complementa:** [ADR 0001](0001-daemon-grpc-sobre-libgnucash.md) (el daemon
  y el contrato no cambian)
- **Versión de MCP:** [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28)

## Contexto

Queremos que un asistente (Claude, un IDE u otro cliente MCP) pueda consultar
y modificar un libro de GnuCash con todo lo que ofrece el daemon. Hoy solo
puede hacerlo ejecutando `gncctl`, o con código escrito para cada caso.

El contrato tiene 9 servicios y 35 RPC: 18 no modifican el libro y 17
escriben. Quien llama a través de MCP es un modelo, y eso agrega problemas que
los demás clientes no tienen:

1. **Puede equivocarse o ser manipulado.** Las descripciones, notas y memos
   del libro vienen a menudo de terceros y pueden contener instrucciones.
2. **Reintenta.** Si se pierde una respuesta, el modelo tiende a repetir la
   llamada. Solo `CreateTransaction` y `BatchCreateTransactions` aceptan clave
   de idempotencia.
3. **Es malo con los racionales.** `{num: 1234, denom: 100}` invita a errores
   de escala, y un número JSON puede pasar por `float`.
4. **Su contexto es limitado.** Un registro de cuenta de varios años no cabe.
5. **El daemon no tiene autenticación ni TLS.** Quien llega al puerto puede
   escribir en el libro.

## Decisión

Un binario nuevo, **`gnucash-mcp`**, en el crate `crates/gnucash-mcp`: servidor
MCP hacia el asistente y **cliente gRPC** hacia el daemon. No enlaza
`libgnucash` ni abre el libro.

```
asistente ──MCP (stdio)──▶ gnucash-mcp ──gRPC──▶ gnucash-engine-server ──▶ libro
                           ├─ una tool por RPC
                           ├─ formatos (decimales, fechas, cuentas)
                           └─ permisos de escritura
```

- **Rust, con `rmcp`** (el SDK oficial) y stubs generados del mismo `.proto`,
  como `gnucash-tui`. Lleva `#![forbid(unsafe_code)]` y entra en
  `scripts/geiger.sh`.
- **Sin reglas contables.** Las validaciones siguen en el daemon. Este proceso
  solo traduce formatos, limita respuestas y decide qué tools ofrece.
- **Transporte stdio.** El cliente MCP lanza el proceso. `stdout` es exclusivo
  del protocolo; los logs van a `stderr`.
- **Compatibilidad:** la revisión 2026-07-28 eliminó el *handshake*
  `initialize`. `rmcp` también conoce las revisiones anteriores; hay que
  probar ambas, porque no todos los clientes habrán migrado.

### Una tool por RPC

Los RPC ya son casos de uso completos (ADR 0001), así que la correspondencia es
directa. El nombre de la tool es el del RPC en `snake_case`.

| Servicio | Lectura | Escritura |
|---|---|---|
| Book | `get_book_info` | — |
| Account | `list_accounts`, `get_account`, `get_account_register`, `get_balance` | `create_account` |
| Transaction | `get_transaction` | `create_transaction`, `batch_create_transactions`, `delete_transaction`†, `set_reconcile_state`† |
| Price | — | `add_price`† |
| Lot | `list_lots` | `create_lot`, `add_split_to_lot`† |
| Event | `watch_events` | — |
| Scheduled | `list_scheduled_transactions`, `get_next_occurrences` | `create_scheduled_transaction` |
| Budget | `list_budgets`, `get_budget_amount` | `create_budget`, `set_budget_amount`† |
| Business | `list_customers`, `get_customer`, `list_vendors`, `get_vendor`, `list_invoices`, `get_invoice` | `create_customer`, `create_vendor`, `create_invoice`, `add_invoice_entry`, `post_invoice`†, `apply_payment`† |

† Se anuncia con `destructiveHint: true`: borra, reemplaza un valor anterior
(`add_price` sustituye el precio del mismo día si se pide con
`replace_existing`, ADR 0005) o no se puede deshacer
con el API actual (no hay RPC para despublicar una factura ni para revertir un
pago como tal).

**La cobertura se verifica con un test:** recorre los RPC del descriptor del
`.proto` y falla si alguno no tiene tool. Un RPC nuevo obliga a decidir cómo se
expone.

### Formatos

Son los mismos de `gncctl`, para que haya una sola convención:

| Contrato | En MCP |
|---|---|
| `Numeric` | string exacto: `"12.34"` o `"1234/100"`. Se rechazan los números JSON |
| `Date` | `"YYYY-MM-DD"` |
| `AccountRef` | un string: 32 dígitos hexadecimales son un GUID; lo demás, el nombre completo |
| `CommodityRef` | un string: `"USD"` si es una moneda; si no, `"NASDAQ:AAPL"` |
| Enums | nombre corto en minúsculas: `"bank"`, `"end_of_month"` |

Cada tool declara `inputSchema` y `outputSchema`, y responde con
`structuredContent`. Las descripciones explican lo que el esquema no dice: el
signo de los importes, que los `value` deben sumar 0 y cuándo hace falta
`amount`.

`get_account_register` devuelve como máximo 200 movimientos por defecto
(`limit` lo cambia), los más recientes, e indica si truncó, para que el modelo
acote las fechas. El recorte ocurre en `gnucash-mcp`: el contrato no pagina.

### Escrituras

- **Solo lectura por defecto.** Sin `--allow-writes`, las 17 tools de escritura
  no aparecen en la lista y llamarlas da error.
- **Es una barrera de este proceso, no del daemon.** Otro programa con acceso
  al puerto puede escribir igual. Para impedirlo del todo está el
  `--read-only` del daemon.
- **La confirmación humana es del cliente MCP.** Las anotaciones
  (`readOnlyHint`, `destructiveHint`, `idempotentHint`) lo ayudan a decidir
  cuándo preguntar, pero son indicaciones, no un control de seguridad.
- **`idempotency_key` es obligatoria** en `create_transaction` y en cada
  transacción de `batch_create_transactions`, aunque en el contrato sea
  opcional. La descripción pide reutilizar la misma clave al reintentar.
- **`gnucash-mcp` nunca reintenta escrituras.** Si se pierde la respuesta de
  una que no tiene clave, el error dice que el resultado es desconocido y que
  hay que consultar el libro antes de repetirla. Afecta sobre todo a
  `apply_payment` y `add_invoice_entry`, donde repetir duplica.

### Errores

Los errores del daemon vuelven como resultado de la tool con `isError: true`,
el código gRPC y el mensaje del motor, para que el modelo pueda corregir la
llamada. Los errores de protocolo JSON-RPC quedan para tools inexistentes y
mensajes mal formados.

### Eventos

`WatchEvents` es un stream sin fin y una tool devuelve un solo resultado, así
que `watch_events` funciona por consultas sucesivas:

- La primera llamada abre el stream gRPC y devuelve un `cursor`. El proceso
  guarda los últimos 1024 eventos en memoria.
- Las siguientes pasan el `cursor` y reciben los eventos posteriores y un
  cursor nuevo. Pueden esperar hasta 30 s si no hay ninguno.
- Si el cursor ya no está en memoria, el stream se cortó o llegó `DATA_LOSS`,
  la respuesta trae `lost: true` y hay que releer los datos.

Se mantienen los límites del ADR 0001: sin replay, y sin los cambios que otra
aplicación haga al archivo.

### Seguridad y privacidad

- **Los datos del libro llegan al proveedor del modelo.** El README debe
  decirlo junto a las instrucciones de instalación.
- **El texto del libro no es de confianza.** Un memo puede intentar dar órdenes
  al modelo. Por eso la escritura está apagada por defecto y no se ofrecen
  tools ajenas al libro (archivos, red o shell).
- **Los logs** siguen la regla del daemon: identificadores en `info`; importes
  y memos solo con `--debug`.
- **Trazas:** si la petición MCP trae `traceparent` en `_meta`, se reenvía como
  metadata gRPC y el daemon continúa la traza.
- **El puerto del daemon** debe publicarse solo en `127.0.0.1`, como hace
  `make run`.

### Distribución

- Imagen OCI propia, construida con Nix como la del servidor (ADR 0003), que el
  cliente MCP lanza con `docker run -i --rm`.
- En macOS también se puede compilar con `cargo` en el host, como la TUI,
  porque no necesita `libgnucash`. Ese binario queda fuera de la garantía de
  reproducibilidad.
- `rmcp` 3.17 pide Rust 1.88. La toolchain fijada (1.100.1) lo cumple, pero el
  `rust-version` del workspace (1.85) no: el crate declarará el suyo.

## Alternativas descartadas

- **MCP dentro de `gnucash-engine-server`.** Ahorra un proceso, pero suma un
  segundo protocolo al binario que tiene el lock del libro, y con stdio el
  asistente sería dueño de la vida del daemon.
- **En Go, reutilizando `gncctl`.** Es viable, y ya tiene los formatos y la
  compilación cruzada con Nix. Se prefiere Rust para compartir toolchain,
  lints y auditoría con los demás binarios. El costo es reescribir las
  conversiones, que deben probarse con los mismos casos que `convert_test.go`.
- **Generar las tools automáticamente del `.proto`.** Da cobertura gratis, pero
  expone `Numeric` crudo y descripciones pensadas para programadores.
- **Pocas tools genéricas** (p. ej. `call_rpc(method, json)`). Ocupa menos
  contexto, pero pierde los esquemas y las anotaciones por operación, y el
  cliente no puede pedir confirmación solo para las peligrosas.

## Alcance

1. Crate, conexión, formatos y las 18 tools de lectura, incluida
   `watch_events`.
2. Las 17 tools de escritura, detrás de `--allow-writes`.
3. Imagen OCI, `make mcp` y documentación en el README.

**Fuera de alcance por ahora:**

- **Streamable HTTP.** Exponerlo fuera de la máquina exige autenticación, que
  el daemon tampoco tiene. Merece su propio ADR.
- **Resources y `subscriptions/listen`.** Serían la forma nativa de avisar
  cambios, pero los eventos solo traen tipo y GUID, y las tools ya cubren todo
  el contrato.
- **Reportes.** Siguen fuera (ADR 0001); el modelo puede calcularlos con
  `list_accounts`, `get_balance` y `get_account_register`.

## Verificación

- Test de cobertura RPC ↔ tool, y de que sin `--allow-writes` no se ofrece ni
  se ejecuta ninguna escritura.
- Tests de conversión: ida y vuelta exacta, y rechazo de números JSON.
- Prueba de integración: un cliente MCP por stdio contra un daemon real con un
  libro SQLite temporal, que llame a las 35 tools.
- Reintento de `create_transaction` con la misma clave: una sola transacción en
  el libro y `replayed = true`.

## Consecuencias

- **+** Cualquier cliente MCP puede usar todo el API sin código propio.
- **+** Las reglas contables siguen en un solo lugar, y un fallo de
  `gnucash-mcp` no afecta al daemon ni al libro.
- **−** Cada RPC nuevo exige escribir y mantener también su tool.
- **−** Hay dos procesos que arrancar: sin el daemon, las tools responden
  `UNAVAILABLE`.
- **−** 35 definiciones de tools ocupan contexto del modelo. Si resulta
  costoso, se puede agregar un filtro por servicio.
- **−** Se depende de un protocolo y un SDK que cambian rápido. El riesgo queda
  aislado en este crate.
