#!/usr/bin/env bash
# Atajo: ejecuta un comando dentro del shell de desarrollo Nix (contenedor).
#   scripts/dev.sh cargo nextest run --workspace
#   scripts/dev.sh cargo clippy --workspace --all-targets
exec "$(dirname "$0")/nix-docker.sh" develop -c "$@"
