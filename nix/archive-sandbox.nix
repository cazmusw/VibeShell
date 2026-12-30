{ pkgs, archivePackage ? import ./archive-library.nix { inherit pkgs; }, sevenZip ? pkgs._7zz, rarPackage ? null, worker ? ../crates/mosaic-archive/helper }:
let
  # Only this runtime closure is visible inside the namespace, not all of /nix/store.
  python = pkgs.python3;
  archive = pkgs.lib.getLib archivePackage;
  lz4bin = pkgs.lib.getBin pkgs.lz4;
  pdf = pkgs.poppler-utils;
  zip = pkgs.zip;
  rootPkgs = [ python archive pdf zip lz4bin ] ++ pkgs.lib.optional (sevenZip != null) sevenZip ++ pkgs.lib.optional (rarPackage != null) rarPackage;
  closure = pkgs.runCommand "mosaic-archive-runtime-paths" {
    exportReferencesGraph = pkgs.lib.concatLists (pkgs.lib.imap0 (i: p: [ "closure${toString i}" p ]) rootPkgs);
  } ''
    mkdir -p "$out"
    grep -h '^/nix/store/' closure* | sort -u > "$out/paths"
  '';
in pkgs.writeShellScriptBin "mosaic-archive-worker" ''
  export MOSAIC_GUARD_BWRAP=${pkgs.bubblewrap}/bin/bwrap
  export MOSAIC_GUARD_PYTHON=${python}/bin/python3
  export MOSAIC_GUARD_CLOSURE=${closure}/paths
  export MOSAIC_GUARD_WORKER=${worker}
  export MOSAIC_GUARD_LIBARCHIVE=${archive}/lib/libarchive.so.13
  export MOSAIC_GUARD_7ZZ=${if sevenZip == null then "unavailable" else "${sevenZip}/bin/7zz"}
  export MOSAIC_GUARD_RAR=${if rarPackage == null then "unavailable" else "${rarPackage}/bin/rar"}
  export MOSAIC_GUARD_LZ4=${lz4bin}/bin/lz4
  export MOSAIC_GUARD_PDF=${pdf}/bin/pdftoppm
  export MOSAIC_GUARD_ZIP=${zip}/bin/zip
  export MOSAIC_GUARD_IONICE=${pkgs.util-linux}/bin/ionice
  exec ${python}/bin/python3 -EsB ${../scripts/archive-sandbox}/launch.py "$@"
''
