{
  lib,
  stdenvNoCC,
  fetchurl,
}:

let
  data = builtins.fromJSON (builtins.readFile ./version.json);
  system = stdenvNoCC.hostPlatform.system;

  asset =
    {
      x86_64-linux = "typeql-lsp-linux-x86_64";
    }
    .${system} or (throw "typeql-lsp: unsupported system ${system}");
in
stdenvNoCC.mkDerivation {
  pname = "typeql-lsp";
  version = data.version;

  # Static musl binary with zero /nix/store references, so a plain fixed-output
  # fetch is enough.
  src = fetchurl {
    url = "https://github.com/atomic-235/typeql-lsp-flake/releases/download/v${data.version}/${asset}";
    hash = data.assets.${system};
  };

  dontUnpack = true;

  installPhase = ''
    runHook preInstall
    install -Dm755 "$src" "$out/bin/typeql-lsp"
    runHook postInstall
  '';

  meta = with lib; {
    description = "Language Server Protocol server for TypeDB TypeQL";
    homepage = "https://github.com/atomic-235/typeql-lsp-flake";
    license = licenses.asl20;
    platforms = [ "x86_64-linux" ];
    mainProgram = "typeql-lsp";
  };
}
