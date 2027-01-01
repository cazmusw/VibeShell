{
  description = "Mosaic shell: panel, Dock and application launcher for Labwc";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/f1e5c356f35d07e7b71a6b5e6c9338e0b029e0c0";
  inputs.home-manager.url = "github:nix-community/home-manager/release-26.05";
  inputs.home-manager.inputs.nixpkgs.follows = "nixpkgs";
  outputs = { self, nixpkgs, home-manager }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      inherit (pkgs) lib;
      src = lib.cleanSourceWith {
        src = ./.;
        filter = path: type: !(lib.elem (baseNameOf path) [ "target" ".git" "result" "flake.nix" "flake.lock" "docs" "nix" ]);
      };
      tools = import ./nix/package.nix { inherit pkgs lib src system; };
      desktopFast = import ./nix/package.nix { inherit pkgs lib src system; withFixtures = false; };
      platform = import ./nix/platform-checks.nix { inherit pkgs lib src system tools; };
      verifyDesktop = import ./nix/verify-desktop.nix { inherit pkgs src; desktop = desktopFast; layerProbe = platform.packages.layer-smoke; labwc = platform.packages.labwc-headless; };
      verifyArchive = import ./nix/verify-archive.nix { inherit pkgs src; desktop = desktopFast; labwc = platform.packages.labwc-headless; };
      homeConfig = home-manager.lib.homeManagerConfiguration {
        inherit pkgs;
        modules = [ self.homeManagerModules.default {
          home.username = "mosaic-fixture";
          home.homeDirectory = "/home/mosaic-fixture";
          home.stateVersion = "26.05";
          programs.mosaic-shell.enable = true;
          programs.mosaic-shell.settings.pins = [ "firefox.desktop" ];
        } ];
      };
    in {
      # Local opt-in factory, not a distributable flake package. The caller supplies
      # an already authorised fixed RARLAB derivation; the default evaluation stays free.
      lib.mkDesktopWithRar = { rarPackage }:
        assert lib.assertMsg (lib.isDerivation rarPackage) "mkDesktopWithRar requires a fixed local RAR package";
        import ./nix/package.nix { inherit pkgs lib src system rarPackage; withFixtures = false; };
      packages.${system} = platform.packages // { default = tools; shellctl = tools; desktop-fast = desktopFast; };
      apps.${system} = {
        verify-desktop = { type = "app"; program = "${verifyDesktop}/bin/mosaic-verify-desktop"; };
        archive-manager = { type = "app"; program = "${desktopFast}/bin/mosaic-archive"; };
        verify-archive = { type = "app"; program = "${verifyArchive}/bin/mosaic-verify-archive"; };
      };
      checks.${system} = platform.checks // {
        home-manager = homeConfig.activationPackage;
        task-manager-workbench = import ./nix/task-manager-workbench-check.nix {
          inherit pkgs src;
          desktop = desktopFast;
          labwc = platform.packages.labwc-headless;
        };
        archive-large-drop = import ./nix/archive-classic-check.nix {
          inherit pkgs src;
          desktop = desktopFast;
          labwc = platform.packages.labwc-headless;
          large = true;
        };
        files-sidebar = import ./nix/files-sidebar-check.nix {
          inherit pkgs src;
          labwc = platform.packages.labwc-headless;
        };
        archive-classic = import ./nix/archive-classic-check.nix {
          inherit pkgs src;
          desktop = desktopFast;
          labwc = platform.packages.labwc-headless;
        };
      };
      homeManagerModules.default = { config, lib, pkgs, ... }: import ./nix/home-manager.nix { inherit config lib pkgs; defaultPackage = tools; };
      devShells.${system}.default = pkgs.mkShell {
        packages = [ pkgs.rustc pkgs.cargo pkgs.rustfmt pkgs.clippy pkgs.pkg-config pkgs.wayland-utils ];
        buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell pkgs.glib ];
      };
    };
}
