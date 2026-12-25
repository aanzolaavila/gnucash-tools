#!/usr/bin/env bash
# Ejecuta nix dentro de un contenedor con la imagen oficial fijada por digest.
# El store (/nix) persiste en un volumen para no recompilar en cada llamada.
#
#   scripts/nix-docker.sh develop -c cargo nextest run --workspace
#   scripts/nix-docker.sh build .#gnucash-engine-server
#   scripts/nix-docker.sh flake check
#   scripts/nix-docker.sh --sh 'nix build … && cat …'   (shell del contenedor)
set -euo pipefail
cd "$(dirname "$0")/.."

# nixos/nix 2.36.1 (lista multi-arquitectura, 2026-12-13)
NIX_IMAGE="nixos/nix:2.36.1@sha256:c6d705b3a31501522d4492c4c136d785618a593ea0f30a6be1cbf3e5d8e0fc90"

# sandbox-fallback = false: si el sandbox de Nix no puede crearse, el build
# falla en vez de correr sin aislamiento (sin él un build vería la red).
# flake-registry vacío: cualquier referencia no fijada (p. ej. `nixpkgs#…`)
# falla en vez de resolverse a una versión que cambia con el tiempo.
NIX_CONFIG_LINES=$'experimental-features = nix-command flakes\nsandbox = true\nmax-jobs = auto\nflake-registry = \nsandbox-fallback = false'

entry='exec nix "$@"'
if [[ "${1:-}" == "--sh" ]]; then
  entry="$2"
  shift 2
fi

tty=()
[[ -t 0 && -t 1 ]] && tty=(-it)

# En un `git worktree`, `.git` es un archivo que apunta al repositorio común
# por ruta absoluta del host. Nix (libgit2) necesita ver ambas rutas tal cual.
worktree=()
if [[ -f .git ]]; then
  common="$(cd "$(git rev-parse --git-common-dir)" && pwd)"
  worktree=(-v "$common:$common" -v "$PWD:$PWD")
fi
# El sandbox de Nix usa namespaces de usuario/montaje/red: el perfil seccomp
# por defecto de Docker los bloquea, crear montajes requiere CAP_SYS_ADMIN, y
# montar un /proc nuevo exige que el del contenedor no tenga rutas enmascaradas.
# Es menos que --privileged: sin acceso a los dispositivos del host.
exec docker run --rm "${tty[@]}" "${worktree[@]}" ${DOCKER_ARGS:-} \
  --cap-add SYS_ADMIN --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
  --security-opt systempaths=unconfined \
  -v "$PWD":/work -w /work \
  -v gnucash-api-nix:/nix \
  -v gnucash-api-nix-cargo:/root/.cargo \
  -v gnucash-api-nix-go:/root/go \
  -e NIX_CONFIG="$NIX_CONFIG_LINES" \
  "$NIX_IMAGE" \
  sh -c "git config --global --add safe.directory /work && $entry" nix "$@"
