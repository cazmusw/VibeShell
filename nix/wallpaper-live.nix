{ pkgs }:
let
  fonts = pkgs.writeText "mosaic-wallpaper-fonts.conf" ''<?xml version="1.0"?><fontconfig><dir>${pkgs.dejavu_fonts}/share/fonts/truetype</dir><cachedir>/tmp/font-cache</cachedir></fontconfig>'';
  closure = pkgs.runCommand "mosaic-browser-closure" {
    exportReferencesGraph = [ "engine-graph" pkgs.electron "font-graph" fonts ];
  } ''
    mkdir -p "$out"
    grep '^/nix/store/' engine-graph font-graph --no-filename | sort -u > "$out/store-paths"
  '' ;
  files = ../scripts/wallpaper-live;
in pkgs.writeShellScriptBin "mosaic-wallpaper-live" ''
  export MOSAIC_BROWSER_EXEC=${pkgs.electron}/bin/electron
  export MOSAIC_BROWSER_BWRAP=${pkgs.bubblewrap}/bin/bwrap
  export MOSAIC_BROWSER_CLOSURE=${closure}/store-paths
  export MOSAIC_BROWSER_FONTS=${fonts}
  exec ${pkgs.python3}/bin/python3 -EsB ${files}/launch.py "$@"
''
