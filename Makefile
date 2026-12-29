IMAGE := gnucash-engine-server:0.1.0-gnucash-5.14
DATA  := $(CURDIR)/data
PORT  := 50051
GOOS   := $(shell uname -s | tr A-Z a-z)
GOARCH := $(shell uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')

.PHONY: help build run test lint asan geiger repro shell gncctl gen tui mcp

help:            ## Muestra esta ayuda
	@grep -E '^[a-z]+:.*##' $(MAKEFILE_LIST) | sed 's/:.*## /\t/'

build:           ## Construye la imagen con Nix y la carga en Docker
	scripts/load-image.sh

run:             ## Corre el servidor (con --debug) y el libro en ./data/book.gnucash
	mkdir -p $(DATA)
	docker run --rm -p 127.0.0.1:$(PORT):50051 -v $(DATA):/data \
	  $(if $(OTLP),-e OTEL_EXPORTER_OTLP_ENDPOINT=$(OTLP)) $(IMAGE) \
	  --listen 0.0.0.0:50051 --book sqlite3:///data/book.gnucash --create-if-missing --debug

test:            ## Tests de integración, doctests y tests del cliente Go
	scripts/dev.sh sh -c 'cargo build -p gnucash-server && cargo nextest run --workspace'
	scripts/dev.sh cargo test --doc -p gnucash
	scripts/dev.sh sh -c 'cd clients/go && go test ./...'

lint:            ## Formato, clippy, gofmt y go vet
	scripts/dev.sh cargo fmt --all --check
	scripts/dev.sh cargo clippy --workspace --all-targets -- -D warnings
	scripts/dev.sh sh -c 'cd clients/go && test -z "$$(gofmt -l .)" && go vet ./...'

asan:            ## Tests del wrapper con AddressSanitizer
	scripts/asan.sh

geiger:          ## Verifica que el unsafe está solo en gnucash / gnucash-sys
	scripts/geiger.sh

repro:           ## Recompila y compara bit a bit (reproducibilidad)
	scripts/nix-docker.sh build .#libgnucash .#gnucash-engine-server .#docker-image .#gncctl .#gnucash-mcp .#mcp-image --rebuild --no-link

shell:           ## Shell de desarrollo de Nix
	scripts/dev.sh bash

gncctl:          ## Compila la CLI Go para esta máquina en target/gncctl
	scripts/dev.sh sh -c 'cd clients/go && CGO_ENABLED=0 GOOS=$(GOOS) GOARCH=$(GOARCH) go build -o /work/target/gncctl ./cmd/gncctl'

gen:             ## Regenera los stubs Go desde proto/
	scripts/gen-go.sh

tui:             ## Corre la TUI (cliente gRPC) contra el servidor de make run
	LIBRARY_PATH=$$(xcrun --show-sdk-path 2>/dev/null)/usr/lib cargo run -p gnucash-tui -- --addr http://127.0.0.1:$(PORT)

mcp:             ## Construye la imagen del servidor MCP y la carga en Docker
	scripts/load-image.sh mcp-image
