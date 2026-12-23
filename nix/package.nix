{ pkgs, lib, src, system, withFixtures ? true }:
pkgs.rustPlatform.buildRustPackage {
  pname = "mosaic-shell-tools";
  version = "0.4.10";
  # Python integration scripts are check inputs, not Rust compilation inputs.
  src = lib.cleanSourceWith {
    inherit src;
    filter = path: type: !(lib.hasInfix "/tests/platform" path);
  };
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ pkgs.rustfmt pkgs.clippy pkgs.pkg-config ];
  nativeCheckInputs = [ pkgs.python3 pkgs.util-linux ];
  buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell ];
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
  MOSAIC_FFMPEG = "${lib.getBin pkgs.ffmpeg-headless}/bin/ffmpeg";
  MOSAIC_FFPROBE = "${lib.getBin pkgs.ffmpeg-headless}/bin/ffprobe";
  MOSAIC_SWAYLOCK = "${pkgs.swaylock}/bin/swaylock";
  buildFeatures = [ "mosaic-shell-tools/desktop" "mosaic-files/desktop" "mosaic-task-manager/desktop" ];
  checkFeatures = [ "mosaic-shell-tools/desktop" "mosaic-files/desktop" "mosaic-task-manager/desktop" ];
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
    test -x $out/bin/mosaic-settings
    test -x $out/bin/mosaic-shell
    test -x $out/bin/mosaic-services
    test -x $out/bin/shellctl
    test -x $out/bin/mosaic-files
    test -x $out/bin/mosaic-task-manager
    test -x $out/bin/mosaic-share-picker
  '';
  postCheck = ''
    python3 tests/architecture.py
    python3 tests/desktop_boundaries.py
    python3 tests/session_entry.py
    python3 tests/test_platform_runner.py
    cargo fmt --all --check
    cargo test --offline --locked -p mosaic-ipc -p mosaic-devices -p mosaic-core
    cargo clippy --offline --locked --workspace --all-targets --features desktop -- -D warnings
  '';
  meta.platforms = [ system ];
}
