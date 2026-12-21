#!/usr/bin/env bash
# Auditoría de `unsafe` con cargo-geiger (versión fijada en flake.lock).
#
# Política (ADR 0002): en el código del proyecto, `unsafe` solo puede estar en
#   - gnucash-sys: bindings generados por bindgen;
#   - gnucash: el wrapper, el único lugar con unsafe escrito a mano;
# y gnucash-server debe declarar #![forbid(unsafe_code)].
# El unsafe de dependencias externas se reporta pero no hace fallar el check.
set -euo pipefail
cd "$(dirname "$0")/.."
exec scripts/nix-docker.sh develop -c sh -euc '
  cargo geiger --manifest-path "$PWD/crates/gnucash-server/Cargo.toml" \
    --all-targets --output-format Json --quiet >| target/geiger.json 2>| target/geiger.log
  jq -r -f scripts/geiger.jq target/geiger.json
'
