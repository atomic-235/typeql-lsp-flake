{
  lib,
  pkgs,
  ...
}:

# Built by CI, not by consumers: the resulting binary is published as the
# release asset that package.nix fetches.
#
# pkgsStatic gives a fully static musl binary, so the asset has no /nix/store
# references and a plain fixed-output fetch can consume it.
let
  data = builtins.fromJSON (builtins.readFile ./version.json);
in
pkgs.pkgsStatic.rustPlatform.buildRustPackage {
  pname = "typeql-lsp";
  version = data.version;

  src = lib.cleanSourceWith {
    src = ./.;
    filter = path: _: baseNameOf path != "target";
  };
  cargoLock.lockFile = ./Cargo.lock;

  doCheck = true;

  meta = with lib; {
    description = "Language Server Protocol server for TypeDB TypeQL";
    homepage = "https://github.com/atomic-235/typeql-lsp-flake";
    license = licenses.asl20;
    platforms = [ "x86_64-linux" ];
    mainProgram = "typeql-lsp";
  };
}
