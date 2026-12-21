IMAGE := gnucash-engine-server:0.1.0-gnucash-5.14
DATA  := $(CURDIR)/data
PORT  := 50051

.PHONY: help build run test lint asan geiger repro shell

help:            ## Muestra esta ayuda
	@grep -E '^[a-z]+:.*##' $(MAKEFILE_LIST) | sed 's/:.*## /\t/'

build:           ## Construye la imagen con Nix y la carga en Docker
	scripts/load-image.sh

run:             ## Corre el servidor con el libro en ./data/book.gnucash
	mkdir -p $(DATA)
	docker run --rm -p $(PORT):50051 -v $(DATA):/data $(IMAGE) \
	  --listen 0.0.0.0:50051 --book sqlite3:///data/book.gnucash --create-if-missing

test:            ## Tests de integración y doctests
	scripts/dev.sh cargo nextest run --workspace
	scripts/dev.sh cargo test --doc -p gnucash

lint:            ## Formato y clippy
	scripts/dev.sh cargo fmt --all --check
	scripts/dev.sh cargo clippy --workspace --all-targets -- -D warnings

asan:            ## Tests del wrapper con AddressSanitizer
	scripts/asan.sh

geiger:          ## Verifica que el unsafe está solo en gnucash / gnucash-sys
	scripts/geiger.sh

repro:           ## Recompila y compara bit a bit (reproducibilidad)
	scripts/nix-docker.sh build .#libgnucash .#gnucash-engine-server .#docker-image --rebuild --no-link

shell:           ## Shell de desarrollo de Nix
	scripts/dev.sh bash
