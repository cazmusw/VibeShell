{ pkgs, editor }:
pkgs.writeTextFile {
  name = "mosaic-settings-apps";
  destination = "/bin/mosaic-settings-apps";
  executable = true;
  text = ''
    #!${pkgs.python3}/bin/python3 -I
    import sys
    sys.path.insert(0, "${../scripts/settings_apps}")
    import apps
    apps.GIT = "${pkgs.gitMinimal}/bin/git"
    apps.NIX = "${pkgs.nix}/bin/nix"
    apps.NIX_STORE = "${pkgs.nix}/bin/nix-store"
    apps.EDITOR = "${editor}/bin/mosaic-nixos-editor"
    apps.GUARD = apps.EDITOR
    sys.exit(apps.main())
  '';
}
