{ pkgs }:
let
  python = pkgs.python3.withPackages (ps: [ ps.pygobject3 ]);
  introspection = with pkgs; [ webkitgtk_4_1 gtk3 glib gobject-introspection gdk-pixbuf pango harfbuzz atk cairo libsoup_3 ];
in pkgs.writeShellScriptBin "mosaic-workshop-browser" ''
  unset GTK_PATH GTK_MODULES GTK_IM_MODULE GIO_EXTRA_MODULES GTK_THEME WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS
  export GIO_EXTRA_MODULES="${pkgs.glib-networking}/lib/gio/modules"
  export SSL_CERT_FILE="${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt" G_TLS_CA_FILE="${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
  export GI_TYPELIB_PATH="${pkgs.lib.makeSearchPath "lib/girepository-1.0" (map pkgs.lib.getLib introspection)}"
  # Separate GSettings, website data and caches from user's normal Steam/browser sessions.
  profile=$(${pkgs.coreutils}/bin/mktemp -d)
  trap '${pkgs.coreutils}/bin/rm -rf -- "$profile"' EXIT
  export HOME="$profile" XDG_CONFIG_HOME="$profile/config" XDG_DATA_HOME="$profile/data" XDG_CACHE_HOME="$profile/cache" GSETTINGS_BACKEND=memory
  ${python}/bin/python3 -I ${../scripts/mosaic-workshop-browser} "$@"
''
