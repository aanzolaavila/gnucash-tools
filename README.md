# gnucash-api

Daemon gRPC que expone el motor original de GnuCash (`libgnucash` 5.14) para
integrarlo desde cualquier lenguaje. Las reglas del motor, y las de la GUI que
replicamos, se aplican en cada operación; nada escribe en SQLite por fuera de
GnuCash.

Diseño y decisiones: [docs/adr/0001-daemon-grpc-sobre-libgnucash.md](docs/adr/0001-daemon-grpc-sobre-libgnucash.md)
Contrato: [proto/gnucash/v1/gnucash.proto](proto/gnucash/v1/gnucash.proto)

## Estructura

```
proto/            contrato gRPC (fuente de verdad; de aquí se generan clientes)
server/           gnucash-engine-server (C++17, enlaza libgnc-engine)
docker/           build de libgnucash sin GUI + servidor
examples/python/  cliente de ejemplo / prueba de humo
docs/adr/         decisiones de arquitectura
```

## Compilar

```bash
docker build -f docker/Dockerfile -t gnucash-engine-server .
```

## Ejecutar

El libro se monta en `/data`. **Haz una copia de tu libro real antes de
probar.**

```bash
docker run --rm -p 50051:50051 -v "$PWD/data:/data" gnucash-engine-server \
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
