# gnucash-api

Daemon gRPC que expone el motor original de GnuCash (`libgnucash` 5.14) para
integrarlo desde cualquier lenguaje. Las reglas del motor, y las de la GUI que
replicamos, se aplican en cada operación; nada escribe en SQLite por fuera de
GnuCash.

Diseño y decisiones:
- [ADR 0001](docs/adr/0001-daemon-grpc-sobre-libgnucash.md): daemon gRPC fuera de proceso
- [ADR 0002](docs/adr/0002-servidor-en-rust.md): implementación en Rust; las invariantes del motor como tipos
- [ADR 0003](docs/adr/0003-build-reproducible-con-nix.md): build reproducible con Nix dentro de Docker

Contrato: [proto/gnucash/v1/gnucash.proto](proto/gnucash/v1/gnucash.proto)

## Uso rápido

```bash
make build    # construye la imagen con Nix y la carga en Docker
make run      # servidor en :50051 con el libro en ./data/book.gnucash
make test     # tests de integración y doctests
make lint     # rustfmt y clippy
make asan     # AddressSanitizer sobre la frontera FFI
make geiger   # unsafe solo en gnucash / gnucash-sys
make repro    # recompila y compara bit a bit
make shell    # shell de desarrollo de Nix
```

`make run DATA=/otra/carpeta PORT=50052` cambia la carpeta del libro y el puerto.
Los targets llaman a los scripts de `scripts/`, descritos abajo.

## Estructura

```
proto/                  contrato gRPC (fuente de verdad; de aquí se generan clientes)
crates/gnucash-sys/     FFI cruda (bindgen) sobre libgnucash
crates/gnucash/         wrapper seguro: todo el unsafe escrito a mano vive aquí
crates/gnucash-server/  servidor gRPC (tonic), #![forbid(unsafe_code)]
flake.nix, flake.lock   build reproducible: versiones exactas de todo (ver abajo)
nix/                    derivaciones: libgnucash 5.14, servidor, imagen OCI, shells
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
docker run --rm -p 50051:50051 -v "$PWD/data:/data" gnucash-engine-server:0.1.0-gnucash-5.14 \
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

El servidor tiene *reflection* activada, así que `grpcurl -plaintext
localhost:50051 list` muestra los servicios.

## Prueba de humo

```bash
pip install grpcio grpcio-tools
python examples/python/smoke_test.py --target localhost:50051
```

Crea cuentas, transacciones y precios, y verifica que se rechacen las
operaciones inválidas: transacción descuadrada, cuenta placeholder, precisión
menor a la del commodity, cuenta duplicada, tipo de padre incompatible y fecha
inválida.

## Generar clientes en otros lenguajes

```bash
# Go
protoc -I proto --go_out=. --go-grpc_out=. proto/gnucash/v1/gnucash.proto
# TypeScript (ts-proto)
protoc -I proto --plugin=protoc-gen-ts_proto=./node_modules/.bin/protoc-gen-ts_proto \
  --ts_proto_out=gen proto/gnucash/v1/gnucash.proto
```
