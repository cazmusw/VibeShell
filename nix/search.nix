{ pkgs }:
pkgs.writeShellScriptBin "mosaic-search" ''
  exec ${pkgs.python3}/bin/python3 -B -E -s ${../crates/mosaic-search}/service.py "$@"
''
