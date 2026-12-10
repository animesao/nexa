{
  description = "Web Server packaged for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.web-server = pkgs.stdenv.mkDerivation {
        name = "web-server-2.3.1";
        src = ./.;
        buildInputs = [ pkgs.openssl pkgs.zlib ];
        buildPhase = ''
          cargo build --release
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 target/release/web-server $out/bin/
        '';
      };
    };
}
