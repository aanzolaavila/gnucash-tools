# Imagen OCI de gnucash-mcp. El cliente MCP la lanza con `docker run -i --rm`.
{ dockerTools, mcp }:
dockerTools.buildLayeredImage {
  name = "gnucash-mcp";
  tag = mcp.version;

  contents = [ dockerTools.fakeNss ];

  config = {
    Entrypoint = [ "${mcp}/bin/gnucash-mcp" ];
    User = "nobody";
    # Dentro del contenedor, 127.0.0.1 no es el host.
    Env = [ "GNUCASH_ADDR=http://host.docker.internal:50051" ];
  };
}
