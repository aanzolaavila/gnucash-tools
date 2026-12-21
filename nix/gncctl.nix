# gncctl: CLI en Go sobre el contrato gRPC. Los módulos salen de go.sum y
# vendorHash fija el contenido de todas las dependencias.
{ lib, buildGoModule }:
let
  root = ../clients/go;
in
buildGoModule {
  pname = "gncctl";
  version = "0.1.0";

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/go.mod")
      (root + "/go.sum")
      (root + "/cmd")
      (root + "/gen")
      (root + "/internal")
    ];
  };
  vendorHash = "sha256-dR4LLgImajX4fzj3ti/ahg//4B8oAx6T3YQ3acH0Q9E=";

  subPackages = [ "cmd/gncctl" ];
  env.CGO_ENABLED = "0"; # binario estático
  ldflags = [ "-s" "-w" ];

  meta = {
    description = "CLI for gnucash-engine-server";
    license = lib.licenses.gpl2Plus;
    mainProgram = "gncctl";
  };
}
