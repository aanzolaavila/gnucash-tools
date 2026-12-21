# gnucash-engine-server. Las dependencias de crates salen de Cargo.lock
# (con hash), así que el build es offline y reproducible.
{
  lib,
  rustPlatform,
  stdenv,
  rustToolchain,
  removeReferencesTo,
  guile,
  libgnucash,
  glib,
  pkg-config,
  protobuf,
  sqlite,
}:
let
  root = ../.;
in
rustPlatform.buildRustPackage {
  pname = "gnucash-engine-server";
  version = "0.1.0";

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/crates")
      (root + "/proto")
    ];
  };
  cargoLock.lockFile = root + "/Cargo.lock";

  cargoBuildFlags = [ "-p" "gnucash-server" ];

  nativeBuildInputs = [ pkg-config protobuf rustPlatform.bindgenHook removeReferencesTo ];
  buildInputs = [ glib libgnucash ];
  # rusqlite (solo en tests, para inspeccionar el archivo) enlaza el sqlite del sistema.
  checkInputs = [ sqlite ];

  env = {
    GNUCASH_PREFIX = "${libgnucash}";
    GNC_DBD_DIR = libgnucash.dbdDir;
    PROTOC = "${protobuf}/bin/protoc";
    # RUSTFLAGS sí aplica a todos los binarios (también a los de test).
    RUSTFLAGS = "-C link-arg=-Wl,-rpath,${libgnucash}/lib:${libgnucash}/lib/gnucash";
  };

  # Las ubicaciones de panic (file!()) incrustan la ruta del directorio de
  # build, que Nix aleatoriza: se normaliza para que el binario sea idéntico.
  preConfigure = ''
    export RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$NIX_BUILD_TOP=/build"
  '';

  # Tests de integración: el motor es global por proceso, nextest aísla cada test.
  useNextest = true;
  cargoTestFlags = [ "--workspace" ];
  preCheck = ''
    export HOME=$TMPDIR
  '';

  # Las rutas de código fuente de std quedan incrustadas en los mensajes de
  # panic y harían depender la imagen de toda la toolchain (rustc, gcc…).
  postFixup = ''
    remove-references-to -t ${rustToolchain} $out/bin/*
  '';
  # Garantías sobre el cierre de la imagen: si la toolchain, el compilador de C
  # o Guile reaparecen en cualquier punto de las dependencias, el build falla.
  disallowedReferences = [ rustToolchain ];
  disallowedRequisites = [ rustToolchain stdenv.cc.cc guile ];

  meta = {
    description = "gRPC server over the GnuCash engine";
    license = lib.licenses.gpl2Plus;
    mainProgram = "gnucash-engine-server";
    platforms = lib.platforms.linux;
  };
}
