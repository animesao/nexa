{
  description = "Code Editor packaged for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.editor = pkgs.stdenv.mkDerivation {
        name = "editor-0.5.0";
        src = ./.;
        buildInputs = [ ];
        buildPhase = ''
          gcc -o editor src/main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 editor $out/bin/
        '';
      };
      packages.aarch64-linux.editor = pkgs.stdenv.mkDerivation {
        name = "editor-0.5.0";
        src = ./.;
        buildPhase = ''
          gcc -o editor src/main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 editor $out/bin/
        '';
      };
    };
}
