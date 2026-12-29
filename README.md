# gnucash-api

Daemon gRPC que expone el motor original de GnuCash (`libgnucash` 5.14) para
integrarlo desde cualquier lenguaje. Las reglas del motor, y las de la GUI que
replicamos, se aplican en cada operación; nada escribe en SQLite por fuera de
GnuCash.

Diseño y decisiones:
- [ADR 0001](docs/adr/0001-daemon-grpc-sobre-libgnucash.md): daemon gRPC fuera de proceso
- [ADR 0002](docs/adr/0002-servidor-en-rust.md): implementación en Rust; las invariantes del motor como tipos
- [ADR 0003](docs/adr/0003-build-reproducible-con-nix.md): build reproducible con Nix dentro de Docker
- [ADR 0004](docs/adr/0004-servidor-mcp-sobre-grpc.md): servidor MCP como cliente del API gRPC
- [ADR 0005](docs/adr/0005-condiciones-de-la-gui.md): condiciones de la GUI de GnuCash que aplica el API
- [ADR 0006](docs/adr/0006-copia-antes-de-modificar.md): copia del libro antes de modificarlo

Contrato: [proto/gnucash/v1/gnucash.proto](proto/gnucash/v1/gnucash.proto)

## Uso rápido

```bash
make build    # construye la imagen con Nix y la carga en Docker
make run      # servidor en :50051 (con --debug), libro en ./data/book.gnucash
make test     # tests de integración, doctests y tests del cliente Go
make lint     # rustfmt, clippy, gofmt y go vet
make asan     # AddressSanitizer sobre la frontera FFI
make geiger   # unsafe solo en gnucash / gnucash-sys
make repro    # recompila y compara bit a bit
make shell    # shell de desarrollo de Nix
make gncctl   # CLI Go para esta máquina en target/gncctl
make gen      # regenera los stubs Go desde proto/
make tui      # TUI estilo GnuCash contra el servidor de make run
make mcp      # construye la imagen del servidor MCP y la carga en Docker
```

`make run DATA=/otra/carpeta PORT=50052` cambia la carpeta del libro y el puerto.
Los targets llaman a los scripts de `scripts/`, descritos abajo.

## Estructura

```
proto/                  contrato gRPC (fuente de verdad; de aquí se generan clientes)
crates/gnucash-sys/     FFI cruda (bindgen) sobre libgnucash
crates/gnucash/         wrapper seguro: todo el unsafe escrito a mano vive aquí
crates/gnucash-server/  servidor gRPC (tonic), #![forbid(unsafe_code)]
crates/gnucash-tui/     TUI (ratatui), cliente gRPC, #![forbid(unsafe_code)]
crates/gnucash-mcp/     servidor MCP (rmcp), cliente gRPC, #![forbid(unsafe_code)]
flake.nix, flake.lock   build reproducible: versiones exactas de todo (ver abajo)
nix/                    derivaciones: libgnucash 5.14, servidor, MCP, imágenes OCI, shells
clients/go/             cliente Go y CLI gncctl
scripts/                ejecutar Nix dentro de Docker (no hace falta Nix en el host)
examples/python/        cliente de ejemplo / prueba de humo
docs/adr/               decisiones de arquitectura
```

## Build reproducible

Todo se construye con Nix dentro de un contenedor, con versiones exactas:

| Qué | Versión fijada | Dónde |
|---|---|---|
| Nix (contenedor) | `nixos/nix:2.36.1` por digest `sha256:c6d705b3…` | `scripts/nix-docker.sh` |
| nixpkgs | commit `278fc098` de `nixos-26.11` + `narHash` | `flake.nix`, `flake.lock` |
| GnuCash | 5.14, tarball verificado por `sha256` | `nix/libgnucash.nix` |
| Rust | stable 1.100.1; nightly 2026-12-15 (solo ASan) | `flake.nix` (rust-overlay fijado) |
| Crates | `Cargo.lock` (con checksums), build offline | `nix/server.nix` |

El registro global de flakes está deshabilitado (`flake-registry =`), así que
cualquier referencia sin fijar falla en vez de resolverse a otra versión. La
imagen se genera con `dockerTools`: mismo commit, mismos bytes (fecha 1970) y
solo el cierre de runtime. `disallowedRequisites` hace fallar el build si la
toolchain, gcc o Guile se cuelan en ella.

El store de Nix persiste en el volumen Docker `gnucash-api-nix`.

```bash
scripts/load-image.sh                          # construye la imagen y la carga en Docker
scripts/nix-docker.sh flake check              # build + tests en el sandbox de Nix
# Reproducibilidad: recompila y compara bit a bit con lo ya construido.
scripts/nix-docker.sh build .#libgnucash .#gnucash-engine-server .#docker-image --rebuild --no-link
```

## Desarrollo

```bash
scripts/dev.sh cargo build -p gnucash-server   # daemon que usan los tests de gnucash-mcp
scripts/dev.sh cargo nextest run --workspace   # tests de integración (un proceso por test)
scripts/dev.sh cargo test --doc -p gnucash     # lo que el compilador debe rechazar
scripts/dev.sh cargo clippy --workspace --all-targets
scripts/asan.sh                                # tests del wrapper con AddressSanitizer
scripts/geiger.sh                              # unsafe solo en gnucash / gnucash-sys
```

El motor de GnuCash es global por proceso: usa `cargo nextest`, no
`cargo test`, para los tests de integración.

## Ejecutar

El libro se monta en `/data`. **Haz una copia de tu libro real antes de
probar.**

```bash
docker run --rm -p 127.0.0.1:50051:50051 -v "$PWD/data:/data" gnucash-engine-server:0.1.0-gnucash-5.14 \
  --listen 0.0.0.0:50051 --book sqlite3:///data/book.gnucash --session-mode per-request
```

| Flag | Descripción |
|---|---|
| `--book URI` | `sqlite3:///ruta`, `xml:///ruta`, `postgres://…`, `mysql://…` |
| `--session-mode persistent` | Mantiene el libro abierto y bloqueado (por defecto) |
| `--session-mode per-request` | Abre y cierra en cada RPC. Las lecturas no toman el lock; las escrituras fallan con `FAILED_PRECONDITION` si GnuCash tiene el libro abierto |
| `--read-only` | Rechaza toda escritura |
| `--create-if-missing` | Crea un libro nuevo si no existe |
| `--account-separator :` | Separador de nombres de cuenta (preferencia de la GUI; por defecto `:`) |
| `--debug` | Logs detallados: petición y respuesta completas, ciclo de vida de la sesión (`make run` lo activa) |

El daemon no tiene autenticación ni TLS: quien llega al puerto puede escribir en
el libro. Por eso el ejemplo y `make run` lo publican solo en `127.0.0.1`.

El servidor tiene *reflection* activada, así que `grpcurl -plaintext
localhost:50051 list` muestra los servicios.

## Copias del libro

Cada vez que el servidor abre el libro, copia el archivo a su misma carpeta
justo antes de la primera modificación: `book.gnucash` →
`book-20261229-010136.gnucash` (UTC, salvo que se defina `TZ` en el
contenedor). Si nada lo modifica, no hay copia; si la copia falla, el cambio se
rechaza. Con `per-request` hay una copia por cada escritura. Las copias no se
borran solas, y con MySQL o Postgres no se hacen
([ADR 0006](docs/adr/0006-copia-antes-de-modificar.md)).

Para volver a una copia, detén el servidor, cierra GnuCash y reemplaza el libro.
Se pierde lo posterior a la copia; el libro actual queda aparte:

```bash
mv data/book.gnucash data/book-descartado.gnucash
cp data/book-20261229-010136.gnucash data/book.gnucash
```

## Logs y OpenTelemetry

El servidor registra cada RPC, también las consultas, con `tracing`: un span
con los identificadores de la petición y una línea al terminar.

```text
INFO CreateAccount{name=Banco type=Bank commodity=USD parent=Activos}: ok elapsed=2.5ms result=account=Activos:Banco guid=6c39…
INFO ListAccounts{include_hidden=false}: ok elapsed=73µs result=accounts=3
WARN GetAccount{account=No:Existe}: rejected elapsed=31µs code=NotFound error="account: account 'No:Existe' not found"
```

- `info`: una línea por acción. `warn`: rechazos de la petición
  (`InvalidArgument`, `NotFound`, `AlreadyExists`, `FailedPrecondition`).
  `error`: fallos del servidor.
- En `info` solo aparecen identificadores (cuentas, GUIDs, moneda, número de
  splits, descripción), nunca importes ni memos.
- `--debug` registra además la petición y la respuesta completas, con
  importes y memos, y lo que hace el motor en su hilo: abrir y cargar el
  libro, tomar y liberar el lock, persistir, y el tiempo en cola de cada job.
- `RUST_LOG` (sintaxis de `EnvFilter`) tiene prioridad sobre ambos.
- Las líneas `* hh:mm:ss WARN <gnc.…>` son el log nativo de GnuCash (C), que
  va aparte.

**OpenTelemetry.** Con `OTEL_EXPORTER_OTLP_ENDPOINT` definido, las trazas y los
logs se exportan por OTLP/gRPC; el resto de la configuración usa las variables
estándar `OTEL_*`. Cada RPC es un span `Server` (`gnucash.v1.AccountService/ListAccounts`)
con un hijo por operación y el atributo `rpc.grpc.status_code`. Si el cliente
envía `traceparent` (W3C Trace Context), el servidor continúa su traza, y los
logs exportados llevan el Trace ID y el Span ID de la petición.

```bash
make run OTLP=http://host.docker.internal:4317   # collector en el host
```

## Prueba de humo

```bash
pip install grpcio grpcio-tools
python examples/python/smoke_test.py --target localhost:50051
```

Crea cuentas, transacciones y precios, y verifica que se rechacen las
operaciones inválidas: transacción descuadrada, cuenta placeholder, precisión
menor a la del commodity, cuenta duplicada, tipo de padre incompatible, fecha
inválida, y reemplazar un precio o desconciliar un split sin confirmarlo.

## CLI: gncctl

`clients/go` es un cliente Go con una CLI que cubre todas las RPC del
contrato. Los stubs generados están en
`clients/go/gen`, versionados; para regenerarlos, `make gen`.

```bash
make gncctl
export GNCCTL_SERVER=localhost:50051         # o --server

target/gncctl book info
target/gncctl account create Activos --type asset --commodity USD --placeholder
target/gncctl account create Banco --type bank --commodity USD --parent Activos
target/gncctl account create Comida --type expense --commodity USD
target/gncctl account list
target/gncctl account get Activos:Banco      # nombre completo o GUID
target/gncctl tx create --date 2026-12-15 --currency USD --description Almuerzo \
  --split Comida=12.34,memo=menú --split Activos:Banco=-12.34
target/gncctl tx get GUID
target/gncctl tx delete GUID
target/gncctl price add EUR --currency USD --value 1.085
```

| Comando | Qué hace |
|---|---|
| `account register`, `account balance` | Movimientos con saldo corrido; saldo a una fecha |
| `tx batch` | Crea un lote de transacciones desde un JSON |
| `split reconcile` | Cambia el estado de conciliación de un split |
| `lot list\|create\|add` | Lotes de una cuenta |
| `customer`, `vendor` | Clientes y proveedores (`create`, `list`, `get`) |
| `invoice create\|add-entry\|post\|get\|list` | Facturas de clientes y de proveedores |
| `payment apply` | Pago aplicado a las facturas abiertas más antiguas |
| `sx list\|create\|next` | Transacciones programadas y sus próximas fechas |
| `budget list\|create\|set\|get` | Presupuestos: monto fijado y valor real por periodo |
| `watch` | Imprime en vivo los eventos del motor, hasta Ctrl-C |

`--help` en cada comando muestra sus flags y un ejemplo. Una factura, de
principio a fin (cada `create` imprime el GUID que usa el paso siguiente):

```bash
target/gncctl account create CxC --type receivable --commodity USD --parent Activos
target/gncctl account create Ventas --type income --commodity USD
target/gncctl customer create ACME --currency USD
target/gncctl invoice create CLIENTE_GUID --date 2026-12-01
target/gncctl invoice add-entry FACTURA_GUID --account Ventas --qty 2 --price 50 --description Consultoría
target/gncctl invoice post FACTURA_GUID --account Activos:CxC --date 2026-12-02 --due 2026-12-30
target/gncctl payment apply CLIENTE_GUID --posted Activos:CxC --transfer Activos:Banco --amount 100
```

- Los números son exactos: `12.34` o `1234/100`, nunca float.
- Un split tiene la forma `CUENTA=VALOR[,amount=X][,memo=Y][,action=Z]`;
  `amount` va en el commodity de la cuenta.
- `-o json` imprime la respuesta protobuf como JSON estable.
- Los errores salen como `error: <código gRPC>: <mensaje del motor>`, con
  código de salida 1.

**Confirmaciones.** Donde la GUI de GnuCash pregunta, el API rechaza la
operación salvo que se confirme: `price add --replace` reemplaza el precio de
ese día y `split reconcile --unreconcile` le quita el estado `y` a un split
([ADR 0005](docs/adr/0005-condiciones-de-la-gui.md)).

**Reintentos y lotes.** `tx create --idempotency-key CLAVE` se puede repetir sin
duplicar la transacción. En `tx batch`, pon `idempotencyKey` en cada
transacción: si el servidor se cae a mitad del lote, en SQL puede quedar
incompleto, y reintentarlo con las mismas claves crea solo las que faltan
([ADR 0001](docs/adr/0001-daemon-grpc-sobre-libgnucash.md)).

El binario también se construye con Nix (`.#gncctl`, estático y
reproducible).

## TUI

`make tui` abre una interfaz de terminal estilo GnuCash: árbol de cuentas,
registro de cada cuenta, y captura y borrado de transacciones. Se compila y
corre en el host (necesita Rust y `protoc`) y es un cliente gRPC más: no enlaza
libgnucash. `F1` muestra los atajos.

```bash
make run                 # en otra terminal
make tui                 # PORT=50052 si el servidor usa otro puerto
```

## Servidor MCP

`gnucash-mcp` permite que un asistente (Claude, un IDE u otro cliente MCP) use el
libro. Es un cliente gRPC del daemon: ofrece una tool por cada RPC, por stdio
([ADR 0004](docs/adr/0004-servidor-mcp-sobre-grpc.md)).

> **Privacidad:** lo que consulte el asistente (cuentas, importes, descripciones,
> memos) se envía al proveedor del modelo.

Primero arranca el daemon con `make run`. Después, instala el servidor MCP de
una de estas dos formas:

```bash
make mcp                                       # imagen gnucash-mcp:0.1.0
cargo install --locked --path crates/gnucash-mcp   # o en el host; necesita Rust y protoc
```

Configuración del cliente MCP con la imagen, en macOS:

```json
{
  "mcpServers": {
    "gnucash": {
      "command": "docker",
      "args": ["run", "-i", "--rm", "gnucash-mcp:0.1.0"]
    }
  }
}
```

En Linux, el contenedor no llega a un puerto publicado en `127.0.0.1`: usa
`["run", "-i", "--rm", "--network", "host", "gnucash-mcp:0.1.0", "--addr", "http://127.0.0.1:50051"]`.
Con el binario del host, `"command": "gnucash-mcp"` basta; en Claude Code:

```bash
claude mcp add gnucash -- gnucash-mcp
```

| Flag | Descripción |
|---|---|
| `--addr URL` | Dirección del daemon (o `GNUCASH_ADDR`). Por defecto `http://127.0.0.1:50051`; en la imagen, `http://host.docker.internal:50051` |
| `--allow-writes` | Ofrece también las 17 tools que modifican el libro. Sin él solo están las 18 de lectura |
| `--debug` | Registra en stderr peticiones y respuestas completas, con importes y memos |

- **`--allow-writes` solo limita a este proceso.** Para que nadie escriba, usa
  `--read-only` en el daemon.
- **Un memo puede contener instrucciones para el modelo.** Con `--allow-writes`,
  deja que el cliente MCP pida confirmación, al menos en las tools marcadas como
  destructivas.
- **Importes como string** (`"12.34"`); los números JSON se rechazan.
- **`create_transaction` exige `idempotency_key`:** repetirla con la misma clave
  no duplica. `gnucash-mcp` nunca reintenta una escritura; si se pierde la
  respuesta, el error dice que el resultado es desconocido.

## Generar clientes en otros lenguajes

```bash
# Go: ver clients/go y scripts/gen-go.sh
# TypeScript (ts-proto)
protoc -I proto --plugin=protoc-gen-ts_proto=./node_modules/.bin/protoc-gen-ts_proto \
  --ts_proto_out=gen proto/gnucash/v1/gnucash.proto
```
