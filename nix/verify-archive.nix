{ pkgs, src, desktop, labwc }:
let
  python = pkgs.python3.withPackages (ps: [ ps.pygobject3 ]);
  worker = import ./archive-sandbox.nix { inherit pkgs; };
  tools = pkgs.lib.makeBinPath [ pkgs.coreutils pkgs.dbus pkgs.glib labwc pkgs.grim pkgs.wtype pkgs.bubblewrap ];
in pkgs.writeShellScriptBin "mosaic-verify-archive" ''
  set -eu
  if [ "$#" -ne 0 ]; then echo "Usage: mosaic-verify-archive" >&2; exit 2; fi
  export PATH="${tools}:$PATH"
  export PYTHONPATH="${pkgs.python3Packages.pygobject3}/${pkgs.python3.sitePackages}"
  export GI_TYPELIB_PATH="${pkgs.lib.makeSearchPath "lib/girepository-1.0" [ pkgs.at-spi2-core pkgs.glib pkgs.gobject-introspection ]}"
  work=$(mktemp -d /tmp/mosaic-verify-archive.XXXXXXXX)
  echo "Isolated reports: $work"
  ${python}/bin/python3 ${src}/tests/platform/archive_sandbox.py ${worker}/bin/mosaic-archive-worker
  ${python}/bin/python3 ${src}/crates/mosaic-archive/helper_tests/packaged.py ${worker}/bin/mosaic-archive-worker --upstream ${(import ./archive-library.nix { inherit pkgs; }).src}
  ${python}/bin/python3 ${src}/tests/platform/archive_integration.py ${desktop}/bin "$work" --registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd
  echo "Verified. Report: $work/report.json"
''
