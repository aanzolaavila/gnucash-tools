# gnucash-mcp: servidor MCP por stdio. Es solo un cliente gRPC, así que no
# depende de libgnucash.
{
  lib,
  rustPlatform,
  stdenv,
  rustToolchain,
  removeReferencesTo,
  protobuf,
}:
let
  root = ../.;
in
rustPlatform.buildRustPackage {
  pname = "gnucash-mcp";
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

  cargoBuildFlags = [ "-p" "gnucash-mcp" ];

  nativeBuildInputs = [ protobuf removeReferencesTo ];
  env.PROTOC = "${protobuf}/bin/protoc";

  # Igual que en nix/server.nix: sin rutas del directorio de build.
  preConfigure = ''
    export RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$NIX_BUILD_TOP=/build"
  '';

  # tests/e2e.rs necesita el daemon: corre en nix/server.nix con el workspace.
  cargoTestFlags = [ "-p" "gnucash-mcp" "--lib" ];

  postFixup = ''
    remove-references-to -t ${rustToolchain} $out/bin/*
  '';
  disallowedReferences = [ rustToolchain ];
  disallowedRequisites = [ rustToolchain stdenv.cc.cc ];

  meta = {
    description = "MCP server (stdio) for gnucash-engine-server";
    license = lib.licenses.gpl2Plus;
    mainProgram = "gnucash-mcp";
    platforms = lib.platforms.linux;
  };
}
