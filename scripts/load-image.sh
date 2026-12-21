#!/usr/bin/env bash
# Construye la imagen OCI con Nix (reproducible) y la carga en Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/nix-docker.sh --sh 'cat "$(nix build .#docker-image --no-link --print-out-paths)"' | docker load
