# ADR 0003 — Build reproducible con Nix dentro de Docker

- **Estado:** aceptado
- **Fecha:** 2026-12-21

## Contexto

El build anterior (Dockerfile sobre `ubuntu:24.04` con `apt-get` y
`rustup stable`) no era reproducible: cada build podía traer otras versiones de
compilador, librerías y toolchain de Rust. Para confiar en el binario que toca
los libros contables, el mismo commit debe producir los mismos artefactos.

## Decisión

- **Nix como sistema de build**, ejecutado dentro de la imagen oficial
  `nixos/nix:2.36.1`, fijada por digest. No hace falta Nix en el host.
- **Todo fijado por contenido:** nixpkgs y rust-overlay por commit y
  `narHash` (`flake.lock`), GnuCash 5.14 por `sha256` del tarball, los crates
  por los checksums de `Cargo.lock`, y Rust stable 1.100.1 / nightly
  2026-12-15. El registro global de flakes está deshabilitado.
- **GnuCash se queda en 5.14**, aunque nixpkgs 26.11 trae 5.17: es la versión
  de la GUI que abre los libros (ver ADR 0001).
- **La imagen OCI la produce `dockerTools.buildLayeredImage`**, sin
  Dockerfile. Contiene solo el cierre de runtime del binario: sin shell ni
  gestor de paquetes, y con fecha fija.
- **Garantías dentro del build:** el binario no puede referenciar la
  toolchain (`disallowedReferences`), y el cierre no puede contener la
  toolchain, gcc ni Guile (`disallowedRequisites`). Guile va en una salida
  aparte de `libgnucash`, porque el motor no lo necesita.
- **Los tests corren en el sandbox de Nix**, sin red, como parte del build
  (`useNextest`).
- **Sandbox real dentro de Docker.** Con los permisos por defecto de Docker,
  Nix no puede crear namespaces y por defecto *desactiva el sandbox en
  silencio* (`sandbox-fallback`). `scripts/nix-docker.sh` da al contenedor lo
  mínimo que necesita (CAP_SYS_ADMIN, seccomp/apparmor sin restringir y `/proc`
  sin rutas enmascaradas; sin `--privileged`) y pone `sandbox-fallback = false`
  para que el build falle si el aislamiento no puede crearse.
- **Rutas de build normalizadas.** Nix 2.36 aleatoriza el directorio de build
  (`/nix/var/nix/builds/nix-N-RANDOM`), y `__FILE__` en C++ y `file!()` en Rust
  lo incrustan en los binarios. Se normaliza con `-ffile-prefix-map` y
  `--remap-path-prefix`.

## Consecuencias

- **+** El mismo commit produce los mismos bytes. Verificado con
  `nix build --rebuild` (recompila en el sandbox y compara bit a bit) para
  `libgnucash`, el servidor y la imagen OCI. Antes de normalizar las rutas,
  `libgnucash` no era determinista.
- **+** El cierre de la imagen bajó de 2.1 GB a unos 200 MB.
- **−** El primer build descarga y compila más (GnuCash desde fuente). El
  store persiste en el volumen `gnucash-api-nix`.
- **−** Actualizar una dependencia es explícito: `nix flake update` y revisar
  el diff de `flake.lock`.
