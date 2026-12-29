#!/usr/bin/env bash
# Construye una imagen OCI con Nix (reproducible) y la carga en Docker.
#   scripts/load-image.sh              imagen del servidor
#   scripts/load-image.sh mcp-image    imagen de gnucash-mcp
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/nix-docker.sh --sh 'cat "$(nix build ".#$1" --no-link --print-out-paths)"' "${1:-docker-image}" | docker load
