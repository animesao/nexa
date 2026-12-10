{
  description = "Example app packaged for nexa-linux organization";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.example-app = pkgs.stdenv.mkDerivation {
        name = "example-app-1.0.0";
        src = ./.;
        buildInputs = [ ];
        buildPhase = ''
          gcc -o example-app src/main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 example-app $out/bin/
        '';
      };
    };
}
