{
  description = "gnucash-api: daemon gRPC sobre libgnucash 5.14, con build reproducible";

  inputs = {
    # Commits exactos (no ramas): flake.lock además fija el hash del contenido.
    nixpkgs.url = "github:NixOS/nixpkgs/278fc0985ac9e8660f513971a9192699f0b63dd1"; # nixos-26.11, 2026-12-19
    rust-overlay = {
      url = "github:oxalica/rust-overlay/61811966f23788444354669db4eaaa843e5a45fb"; # 2026-12-20
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, nixpkgs, rust-overlay }:
    let
      systems = [ "aarch64-linux" "x86_64-linux" ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );

      # Toolchains con versión exacta.
      rustStable =
        pkgs:
        pkgs.rust-bin.stable."1.100.1".default.override {
          extensions = [ "clippy" "rustfmt" "rust-src" ];
        };
      # Nightly solo para AddressSanitizer (-Zsanitizer=address).
      rustNightly =
        pkgs:
        pkgs.rust-bin.nightly."2026-12-15".default.override {
          extensions = [ "rust-src" ];
        };

      build =
        pkgs:
        let
          rust = rustStable pkgs;
          rustPlatform = pkgs.makeRustPlatform { cargo = rust; rustc = rust; };
          libgnucash = pkgs.callPackage ./nix/libgnucash.nix { };
          server = pkgs.callPackage ./nix/server.nix {
            inherit libgnucash rustPlatform;
            rustToolchain = rust;
          };
          image = pkgs.callPackage ./nix/image.nix { inherit libgnucash server; };
          gncctl = pkgs.callPackage ./nix/gncctl.nix { };
          mcp = pkgs.callPackage ./nix/mcp.nix { inherit rustPlatform; rustToolchain = rust; };
          mcpImage = pkgs.callPackage ./nix/mcp-image.nix { inherit mcp; };
        in
        { inherit rust rustPlatform libgnucash server image gncctl mcp mcpImage; };
    in
    {
      packages = forAllSystems (
        pkgs:
        let b = build pkgs; in
        {
          inherit (b) libgnucash gncctl;
          gnucash-engine-server = b.server;
          docker-image = b.image;
          gnucash-mcp = b.mcp;
          mcp-image = b.mcpImage;
          default = b.server;
        }
      );

      # `nix flake check`: compila y corre los tests (nextest) en el sandbox.
      checks = forAllSystems (pkgs: {
        inherit (build pkgs) server gncctl mcp;
      });

      devShells = forAllSystems (
        pkgs:
        let
          b = build pkgs;
          common = import ./nix/dev-env.nix { inherit pkgs; inherit (b) libgnucash; };
        in
        {
          default = pkgs.mkShell (common // {
            packages = common.packages ++ [
              b.rust
              pkgs.cargo-nextest
              pkgs.cargo-geiger
              # Cliente Go (clients/go)
              pkgs.go
              pkgs.protoc-gen-go
              pkgs.protoc-gen-go-grpc
            ];
          });
          # AddressSanitizer sobre la frontera FFI (ver scripts/asan.sh).
          asan = pkgs.mkShell (common // {
            packages = common.packages ++ [ (rustNightly pkgs) pkgs.cargo-nextest ];
            CARGO_TARGET_DIR = "target/asan";
            RUSTFLAGS = "-Zsanitizer=address";
            RUSTDOCFLAGS = "-Zsanitizer=address";
            # GnuCash y glib liberan poco al salir: las fugas al terminar el
            # proceso no son errores de memoria. Lo que importa es el uso
            # inválido (use-after-free, overflow, double free).
            ASAN_OPTIONS = "detect_leaks=0:abort_on_error=1:symbolize=1";
          });
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
