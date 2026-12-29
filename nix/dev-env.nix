# Entorno común de los shells de desarrollo (stable y asan).
{ pkgs, libgnucash }:
{
  packages = [
    libgnucash
    pkgs.glib
    pkgs.pkg-config
    pkgs.protobuf
    pkgs.sqlite # rusqlite
    pkgs.jq # scripts/geiger.sh
    pkgs.rustPlatform.bindgenHook # LIBCLANG_PATH y headers de libc para bindgen
  ];
  GNUCASH_PREFIX = "${libgnucash}";
  GNC_DBD_DIR = libgnucash.dbdDir;
  PROTOC = "${pkgs.protobuf}/bin/protoc";
  # rustc-link-arg no se propaga a los dependientes de gnucash-sys.
  LD_LIBRARY_PATH = "${libgnucash}/lib:${libgnucash}/lib/gnucash";
}
