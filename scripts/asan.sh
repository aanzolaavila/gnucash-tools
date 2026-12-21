#!/usr/bin/env bash
# Corre los tests del wrapper (toda la frontera FFI) con AddressSanitizer.
#
# Usa el nightly fijado en flake.nix. Se instrumenta todo el código Rust del
# workspace y sus dependencias; el runtime de ASan intercepta malloc/free de
# todo el proceso (también los de GnuCash y glib), así que un use-after-free o
# double free de memoria del motor desde Rust se detecta igual. std queda sin
# instrumentar: -Zbuild-std es incompatible con panic=abort en los tests.
# --target es obligatorio: así los build scripts (bindgen) no se instrumentan.
#
# Antes de los tests corre un canario (un use-after-free deliberado): si ASan
# no lo detecta, el script falla, y así "los tests pasan" no puede significar
# "ASan no estaba activo".
set -euo pipefail
cd "$(dirname "$0")/.."
exec scripts/nix-docker.sh develop .#asan -c sh -euc '
  target=$(rustc -vV | sed -n "s/^host: //p")

  canary=$CARGO_TARGET_DIR/canary
  mkdir -p "$canary"
  cat > "$canary/main.rs" <<RS
fn main() {
    let b = Box::new(42u64);
    let p: *const u64 = &*b;
    drop(b);
    // SAFETY: ninguna; es el error que ASan debe detectar.
    println!("{}", unsafe { std::ptr::read_volatile(p) });
}
RS
  rustc --edition 2024 --target "$target" -g $RUSTFLAGS "$canary/main.rs" -o "$canary/uaf"
  if "$canary/uaf" >"$canary/out.txt" 2>&1; then
    echo "ERROR: ASan no detectó el use-after-free del canario" >&2; exit 1
  fi
  grep -q "heap-use-after-free" "$canary/out.txt" || { cat "$canary/out.txt" >&2; exit 1; }
  echo "canario: ASan detecta heap-use-after-free"

  cargo nextest run -p gnucash -p gnucash-sys --target "$target" "$@"

  bins=$(find "$CARGO_TARGET_DIR/$target/debug" -type f -name "engine-*" -perm -u+x)
  [ -n "$bins" ] || { echo "ERROR: no se encontraron binarios de test" >&2; exit 1; }
  for bin in $bins; do
    grep -q __asan_init "$bin" || { echo "ERROR: $bin no está instrumentado" >&2; exit 1; }
  done
  echo "binarios de test instrumentados con ASan: $(echo "$bins" | wc -l)"
' asan "$@"
