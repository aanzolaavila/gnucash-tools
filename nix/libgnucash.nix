# libgnucash 5.14 sin GUI: motor + backends (XML, SQLite/MySQL/Postgres vía libdbi).
# Versión fijada a la de la GUI que abre los libros (Gnucash.app 5.14): una
# versión más nueva podría activar features en el libro que esa GUI no conoce.
{
  lib,
  stdenv,
  fetchurl,
  cmake,
  ninja,
  pkg-config,
  gettext,
  swig,
  perl,
  libxslt,
  glib,
  libxml2,
  zlib,
  guile,
  icu,
  boost,
  libdbi,
  libdbi-drivers,
  gtest,
}:
stdenv.mkDerivation (finalAttrs: {
  pname = "libgnucash";
  version = "5.14";

  src = fetchurl {
    url = "https://github.com/Gnucash/gnucash/releases/download/${finalAttrs.version}/gnucash-${finalAttrs.version}.tar.bz2";
    hash = "sha256-DG/SAhTahqmgRDNZ97YtmivU7YAv1oCFPaS3V6NxrJE=";
  };

  nativeBuildInputs = [ cmake ninja pkg-config gettext swig perl libxslt ];
  buildInputs = [ glib libxml2 libxslt zlib guile icu boost libdbi libdbi-drivers gtest ];

  cmakeFlags = [
    (lib.cmakeBool "WITH_GNUCASH" false) # solo la librería, sin GTK
    (lib.cmakeBool "WITH_PYTHON" false)
    (lib.cmakeBool "WITH_AQBANKING" false)
    (lib.cmakeBool "WITH_OFX" false)
    (lib.cmakeBool "WITH_SQL" true)
    (lib.cmakeFeature "GNC_DBD_DIR" "${libdbi-drivers}/lib/dbd")
  ];

  env = {
    GNC_DBD_DIR = "${libdbi-drivers}/lib/dbd";
    GUILE_AUTO_COMPILE = "0";
    NIX_CFLAGS_COMPILE = "-Wno-error";
  };

  # __FILE__ (macros de log, asserts) incrusta la ruta del directorio de build,
  # que Nix aleatoriza en cada build: se normaliza para que el binario no cambie.
  preConfigure = ''
    export NIX_CFLAGS_COMPILE+=" -ffile-prefix-map=$NIX_BUILD_TOP=/build"
  '';

  # Los tests de GnuCash dependen de zonas horarias del sistema (ver el
  # paquete gnucash de nixpkgs); los nuestros corren en nix/server.nix.
  doCheck = false;

  # `out`: motor, core-utils y backends (lo que usa la API).
  # `guile`: reportes y scripting en Guile, que la API no usa. Separarlo evita
  # que el cierre del motor arrastre Guile y, con él, gcc y headers de libc.
  outputs = [ "out" "guile" ];

  postInstall = ''
    # Los ejecutables (finance-quote-wrapper, en Perl) arrastrarían Perl.
    rm -rf $out/bin

    mkdir -p $guile/lib
    mv $out/lib/libgnucash-guile.so $out/lib/libgnc-expressions*.so \
       $out/lib/libgnc-locale-tax.so $guile/lib/
    (cd $out && find lib share -mindepth 1 -maxdepth 2 -type d -name guile) |
      while read -r d; do
        mkdir -p "$guile/$(dirname "$d")"
        mv "$out/$d" "$guile/$d"
      done
  '';

  passthru.dbdDir = "${libdbi-drivers}/lib/dbd";

  meta = {
    description = "GnuCash engine library (no GUI)";
    homepage = "https://www.gnucash.org/";
    license = lib.licenses.gpl2Plus;
    platforms = lib.platforms.linux;
  };
})
