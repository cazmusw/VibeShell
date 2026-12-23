# Scope the upstream security update to the archive worker. Never replace the host's library.
{ pkgs }:
if pkgs.lib.versionAtLeast pkgs.libarchive.version "3.8.11" then pkgs.libarchive
else pkgs.libarchive.overrideAttrs (previous: {
  buildInputs = (previous.buildInputs or []) ++ [ pkgs.lz4 ];
  version = "3.8.11";
  # Release tarballs already contain these generated indices. Nixpkgs adjusts
  # its sandbox-only upstream test matrix; regenerate the lists from remaining C sources.
  postPatch = (previous.postPatch or "") + ''
    rm -f libarchive/test/list.h cpio/test/list.h tar/test/list.h cat/test/list.h unzip/test/list.h
  '';
  src = pkgs.fetchurl {
    urls = [
      "https://github.com/libarchive/libarchive/releases/download/v3.8.11/libarchive-3.8.11.tar.xz"
      "https://www.libarchive.org/downloads/libarchive-3.8.11.tar.xz"
    ];
    hash = "sha256-o9wIcrGznaNNwY7xuUTw8R/9N0JdcK4EvmeSefHPQ9I=";
  };
})
