{ pkgs, lib, src, system, withFixtures ? true, rarPackage ? null }:
let
  archiveLib = import ./archive-library.nix { inherit pkgs; };
  nixosEditor = import ./nixos-editor.nix { inherit pkgs; };
in pkgs.rustPlatform.buildRustPackage {
  pname = "mosaic-shell-tools";
  version = "0.4.10";
  # Python integration scripts are check inputs, not Rust compilation inputs.
  src = lib.cleanSourceWith {
    inherit src;
    filter = path: _: !(lib.hasInfix "/tests/platform" path || lib.hasSuffix "/nix/platform-checks.nix" path);
  };
  # A PATH command or a derivation without the fixed executable cannot enable RAR.
  preBuild = lib.optionalString (rarPackage != null) ''
    test -x ${rarPackage}/bin/rar || { echo "Missing fixed RARLAB executable" >&2; exit 1; }
  '';
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ pkgs.rustfmt pkgs.clippy pkgs.pkg-config ];
  nativeCheckInputs = [ pkgs.python3 pkgs.util-linux pkgs.gitMinimal ];
  buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell ];
  MOSAIC_WINDOWS_DIALOG = "${pkgs.zenity}/bin/zenity";
  MOSAIC_SEARCH_WORKER = "${import ./search.nix { inherit pkgs; }}/bin/mosaic-search";
  MOSAIC_NIXOS_EDITOR = "${nixosEditor}/bin/mosaic-nixos-editor";
  MOSAIC_SETTINGS_APPS = "${import ./settings-apps.nix { inherit pkgs; editor = nixosEditor; }}/bin/mosaic-settings-apps";
  MOSAIC_PACTL = "${pkgs.pulseaudio}/bin/pactl";
  MOSAIC_SETPRIV = "${pkgs.util-linux}/bin/setpriv";
  MOSAIC_GTK_ICON_DIR = "${pkgs.adwaita-icon-theme}/share/icons";
  MOSAIC_DESKTOP_SCHEMA_DIR = "${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}/glib-2.0/schemas";
  MOSAIC_GTK_SCHEMA_DIR = "${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}/glib-2.0/schemas";
  MOSAIC_GRIM = "${pkgs.grim}/bin/grim";
  MOSAIC_CURL = "${pkgs.curl}/bin/curl";
  MOSAIC_WLR_RANDR = "${pkgs.wlr-randr}/bin/wlr-randr";
  MOSAIC_WORKSHOP_BROWSER = "${import ./workshop-browser.nix { inherit pkgs; }}/bin/mosaic-workshop-browser";
  MOSAIC_WALLPAPER_LIVE = "${import ./wallpaper-live.nix { inherit pkgs; }}/bin/mosaic-wallpaper-live";
  MOSAIC_ARCHIVE_COMPONENTS = "libarchive ${archiveLib.version} (BSD); 7-Zip ${pkgs._7zz.version} (LGPL/BSD, free build); Python ${pkgs.python3.version} (PSF); Poppler ${pkgs.poppler-utils.version} (GPL); Info-ZIP ${pkgs.zip.version} (Info-ZIP); Bubblewrap ${pkgs.bubblewrap.version} (LGPL); BLAKE3 ${pkgs.b3sum.version} (CC0/Apache-2.0)";
  MOSAIC_ARCHIVE_RAR = if rarPackage == null then "0" else "1";
  MOSAIC_ARCHIVE_SEVENZIP = "1";
  MOSAIC_ARCHIVE_SCHEMA_DIR = pkgs.runCommand "mosaic-archive-schemas" {} ''
    mkdir -p $out
    cp ${../assets/org.mosaic.Archive.Integration.gschema.xml} $out/org.mosaic.Archive.Integration.gschema.xml
    ${pkgs.glib.dev}/bin/glib-compile-schemas --strict $out
  '';
  MOSAIC_ARCHIVE_WORKER = "${import ./archive-sandbox.nix { inherit pkgs rarPackage; }}/bin/mosaic-archive-worker";
  MOSAIC_ARCHIVE_CKSUM = "${pkgs.coreutils}/bin/cksum";
  MOSAIC_ARCHIVE_B3SUM = "${pkgs.b3sum}/bin/b3sum";
  MOSAIC_ARCHIVE_BENCHMARK = "${pkgs.writeShellScript "mosaic-archive-benchmark" ''
    export MOSAIC_ARCHIVE_TIME=${pkgs.time}/bin/time
    export MOSAIC_ARCHIVE_BSDTAR=${import ./archive-library.nix { inherit pkgs; }}/bin/bsdtar
    export MOSAIC_ARCHIVE_7ZZ=${pkgs._7zz}/bin/7zz
    exec ${pkgs.python3}/bin/python3 ${../scripts/archive-benchmark} "$@"
  ''}";
  MOSAIC_FFMPEG = "${lib.getBin pkgs.ffmpeg-headless}/bin/ffmpeg";
  MOSAIC_FFPROBE = "${lib.getBin pkgs.ffmpeg-headless}/bin/ffprobe";
  MOSAIC_SWAYLOCK = "${pkgs.swaylock}/bin/swaylock";
  buildFeatures = [ "mosaic-shell-tools/desktop" "mosaic-files/desktop" "mosaic-task-manager/desktop" "mosaic-archive/desktop" ];
  checkFeatures = [ "mosaic-shell-tools/desktop" "mosaic-files/desktop" "mosaic-task-manager/desktop" "mosaic-archive/desktop" ];
  doCheck = withFixtures;
  postBuild = lib.optionalString withFixtures ''
    cargo build --offline --locked -p mosaic-shell-tools --features desktop --example tray-fixture --example desktop-drop-fixture --example wifi-fixture --example bluetooth-fixture --example brightness-fixture --example power-fixture --release --target ${pkgs.stdenv.hostPlatform.rust.rustcTarget}
  '';
  postInstall = lib.optionalString withFixtures ''
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/tray-fixture $out/libexec/tray-fixture
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/desktop-drop-fixture $out/libexec/desktop-drop-fixture
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/wifi-fixture $out/libexec/wifi-fixture
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/bluetooth-fixture $out/libexec/bluetooth-fixture
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/brightness-fixture $out/libexec/brightness-fixture
    install -Dm755 target/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/release/examples/power-fixture $out/libexec/power-fixture
  '' + ''
    install -m755 scripts/mosaic-session $out/bin/mosaic-session
    substituteInPlace $out/bin/mosaic-session \
      --replace-fail 'setsid=setsid' 'setsid=${pkgs.util-linux}/bin/setsid'
    install -Dm755 scripts/mosaic-alt-tab $out/bin/mosaic-alt-tab
    substituteInPlace $out/bin/mosaic-alt-tab \
      --replace-fail '/usr/bin/env python3' '${pkgs.python3}/bin/python3'
    install -Dm644 assets/org.mosaic.Files.desktop $out/share/applications/org.mosaic.Files.desktop
    substituteInPlace $out/share/applications/org.mosaic.Files.desktop \
      --replace-fail 'Exec=mosaic-files' "Exec=$out/bin/mosaic-files"
    install -Dm644 assets/org.freedesktop.FileManager1.service $out/share/dbus-1/services/org.freedesktop.FileManager1.service
    substituteInPlace $out/share/dbus-1/services/org.freedesktop.FileManager1.service \
      --replace-fail 'Exec=mosaic-files' "Exec=$out/bin/mosaic-files"
    install -Dm644 assets/org.mosaic.TaskManager.desktop $out/share/applications/org.mosaic.TaskManager.desktop
    substituteInPlace $out/share/applications/org.mosaic.TaskManager.desktop \
      --replace-fail 'Exec=mosaic-task-manager' "Exec=$out/bin/mosaic-task-manager"
    install -Dm644 assets/org.mosaic.Settings.desktop $out/share/applications/org.mosaic.Settings.desktop
    substituteInPlace $out/share/applications/org.mosaic.Settings.desktop --replace-fail 'Exec=mosaic-settings' "Exec=$out/bin/mosaic-settings"
    install -Dm644 assets/org.mosaic.Archive.desktop $out/share/applications/org.mosaic.Archive.desktop
    substituteInPlace $out/share/applications/org.mosaic.Archive.desktop --replace-fail 'Exec=mosaic-archive' "Exec=$out/bin/mosaic-archive"
    install -Dm644 assets/org.mosaic.Archive.svg $out/share/icons/hicolor/scalable/apps/org.mosaic.Archive.svg
    test -x $out/bin/mosaic-archive
    test -x $out/bin/mosaic-windows
    test -x $out/bin/mosaic-settings
    test -x $out/bin/mosaic-shell
    test -x $out/bin/mosaic-services
    test -x $out/bin/shellctl
    test -x $out/bin/mosaic-files
    test ! -e $out/bin/mosaic-folder-index
    test -x $out/bin/mosaic-task-manager
    test -x $out/bin/mosaic-share-picker
  '';
  postCheck = ''
    MOSAIC_LIBARCHIVE=${lib.getLib archiveLib}/lib/libarchive.so.13 python3 -B crates/mosaic-archive/helper_tests/operation_matrix.py
    python3 tests/architecture.py
    python3 tests/desktop_boundaries.py
    python3 tests/session_entry.py
    python3 tests/test_platform_runner.py
    # Real metadata contracts run on the native CI host; keep every other check here.
    python3 -B tests/fs_test_context.py builder
    python3 -B -m unittest discover -s tests -p 'test_search_*.py'
    cargo fmt --all --check
    cargo test --offline --locked -p mosaic-ipc -p mosaic-devices -p mosaic-core
    cargo clippy --offline --locked --workspace --all-targets --features desktop -- -D warnings
  '';
  meta.platforms = [ system ];
}
