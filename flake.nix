{
  description = "Fuji Bridge v2 — Native NixOS (pure lean-ui + Rust daemon) & Android client for Fujifilm X-series cameras";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    lean-ui = {
      url = "github:lfglabs-dev/lean-ui/484908a5371e1733e4b1ee5677fff8281f2807bc";
      flake = false;
    };
  };

  outputs = { self, nixpkgs, lean-ui }:
    let
      systems = [ "aarch64-linux" "x86_64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };
          fuji-bridge = pkgs.callPackage ./nix/package.nix { inherit lean-ui; };
        in
        {
          inherit fuji-bridge;
          fuji-bridged = fuji-bridge;
          fuji-bridge-cli = fuji-bridge;
          default = fuji-bridge;
        }
      );

      overlays.default = final: _prev: {
        fuji-bridge = self.packages.${final.stdenv.hostPlatform.system}.fuji-bridge;
      };

      nixosModules.default = import ./nix/nixos-module.nix;
      homeManagerModules.default = import ./nix/hm-module.nix;

      devShells = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          default = pkgs.mkShell {
            buildInputs = [
              pkgs.rustc
              pkgs.cargo
              pkgs.clang
              pkgs.lld
              pkgs.pkg-config
              pkgs.python3
              pkgs.rclone
              pkgs.wayland
              pkgs.libxkbcommon
              pkgs.vulkan-loader
              pkgs.vulkan-headers
              pkgs.glslang
              pkgs.harfbuzz
              pkgs.freetype
              pkgs.fontconfig
            ];
            CC = "clang";
          };
        }
      );
    };
}
