{ pkgs }:
pkgs.runCommand "mosaic-nixos-editor" {} ''
  mkdir -p $out/bin
  substitute ${../scripts/mosaic-nixos-editor} $out/bin/mosaic-nixos-editor \
    --replace-fail '/usr/bin/env python3' '${pkgs.python3}/bin/python3 -I' \
    --replace-fail '@profile_options@' '${../assets/nixos-options.json}' \
    --replace-fail '@git@' '${pkgs.git}/bin/git' \
    --replace-fail '@nix@' '${pkgs.nix}/bin/nix' \
    --replace-fail '@nix_instantiate@' '${pkgs.nix}/bin/nix-instantiate' \
    --replace-fail '@nix_store@' '${pkgs.nix}/bin/nix-store' \
    --replace-fail '@bash@' '${pkgs.bash}/bin/bash'
  chmod 0555 $out/bin/mosaic-nixos-editor
''
