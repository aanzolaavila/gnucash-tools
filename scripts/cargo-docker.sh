#!/usr/bin/env bash
# Ejecuta cargo dentro del contenedor rust-dev (libgnucash solo existe ahí).
#   scripts/cargo-docker.sh build
#   scripts/cargo-docker.sh nextest run
set -euo pipefail
cd "$(dirname "$0")/.."
IMAGE=gnucash-api/rust-dev:5.14
if ! docker image inspect "$IMAGE" >/dev/null 2>&1 || [[ "${REBUILD:-0}" == 1 ]]; then
  docker build -f docker/Dockerfile --target rust-dev -t "$IMAGE" .
fi
exec docker run --rm ${DOCKER_ARGS:-} \
  -v "$PWD":/work \
  -v gnucash-api-cargo-registry:/opt/cargo/registry \
  -v gnucash-api-target:/work/target \
  "$IMAGE" cargo "$@"
