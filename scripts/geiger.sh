#!/usr/bin/env bash
# Auditoría de `unsafe` con cargo-geiger (versión fijada en flake.lock).
#
# Política (ADR 0002): en el código del proyecto, `unsafe` solo puede estar en
#   - gnucash-sys: bindings generados por bindgen;
#   - gnucash: el wrapper, el único lugar con unsafe escrito a mano;
# y gnucash-server, gnucash-tui y gnucash-mcp deben declarar #![forbid(unsafe_code)].
# El unsafe de dependencias externas se reporta pero no hace fallar el check.
set -euo pipefail
cd "$(dirname "$0")/.."
# Directorio de build propio: geiger lee los .d de dep-info, y un `cargo`
# corrido en el host deja ahí rutas que no existen dentro del contenedor.
exec scripts/nix-docker.sh develop -c sh -euc '
  export CARGO_TARGET_DIR="$PWD/target/geiger"
  for c in gnucash-server gnucash-tui gnucash-mcp; do
    echo "== $c"
    cargo geiger --manifest-path "$PWD/crates/$c/Cargo.toml" \
      --all-targets --output-format Json --quiet >| target/geiger-$c.json 2>| target/geiger-$c.log
    jq -r -f scripts/geiger.jq target/geiger-$c.json
  done
'
