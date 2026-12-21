# Imagen OCI del servidor, construida por Nix: mismo commit => mismos bytes.
# Contiene solo el cierre de dependencias del binario (sin shell ni gestor de
# paquetes).
{
  dockerTools,
  tzdata,
  libgnucash,
  server,
}:
dockerTools.buildLayeredImage {
  name = "gnucash-engine-server";
  tag = "${server.version}-gnucash-${libgnucash.version}";

  contents = [ dockerTools.fakeNss tzdata ];
  extraCommands = ''
    mkdir -p data tmp
    chmod 1777 tmp
  '';

  config = {
    Entrypoint = [ "${server}/bin/gnucash-engine-server" ];
    Cmd = [
      "--listen" "0.0.0.0:50051"
      "--book" "sqlite3:///data/book.gnucash"
      "--session-mode" "persistent"
    ];
    Env = [
      "GNC_DBD_DIR=${libgnucash.dbdDir}"
      "HOME=/tmp"
      "TZDIR=${tzdata}/share/zoneinfo"
    ];
    ExposedPorts."50051/tcp" = { };
    Volumes."/data" = { };
    WorkingDir = "/data";
  };
}
