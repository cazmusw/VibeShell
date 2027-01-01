{ pkgs, lib, src, system, tools }:
let
  layerProbe = pkgs.stdenv.mkDerivation {
    pname = "mosaic-layer-smoke";
    version = "0.0.1";
    inherit src;
    nativeBuildInputs = [ pkgs.rustc ];
    buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell pkgs.glib ];
    buildPhase = ''
      rustc --edition=2024 -O probes/layer-smoke.rs -o layer-smoke \
        -L native=${pkgs.gtk4}/lib \
        -L native=${pkgs.gtk4-layer-shell}/lib \
        -L native=${pkgs.glib}/lib \
        -C link-arg=-Wl,-rpath,${lib.makeLibraryPath [ pkgs.gtk4 pkgs.gtk4-layer-shell pkgs.glib ]}
    '';
    installPhase = ''
      mkdir -p $out/bin
      cp layer-smoke $out/bin/
    '';
    meta.platforms = [ system ];
  };
  headlessLabwc = pkgs.labwc.overrideAttrs (_: {
    mesonFlags = [ "-Dxwayland=disabled" ];
  });
  previewLabwc = (pkgs.labwc.override { wlroots_0_19 = pkgs.wlroots_0_20; }).overrideAttrs (old: {
    version = "0.20.3";
    src = pkgs.fetchFromGitHub {
      owner = "labwc";
      repo = "labwc";
      tag = "0.20.3";
      hash = "sha256-L5PsNd/uiVGnU15DhWX/v9vKSkO4VhgOGV1HtcAzd5A=";
    };
    patches = (old.patches or [ ]) ++ [
      ../patches/labwc-force-close.patch
      ../patches/labwc-auto-fullscreen.patch
      ../patches/labwc-preview-identifier.patch
      ../patches/labwc-dock-edge-hooks.patch
    ];
    postPatch = (old.postPatch or "") + ''
      cp ${../protocol/mosaic-dock-edge-v1.xml} protocols/mosaic-dock-edge-v1.xml
      cp ${../integrations/labwc-dock-edge}/mosaic-dock-edge.c src/
      cp ${../integrations/labwc-dock-edge}/*.h include/
    '';
  });
  forceHeadlessLabwc = previewLabwc.overrideAttrs (_: {
    mesonFlags = [ "-Dxwayland=disabled" "-Dsystemd-session=disabled" ];
  });
  scaleCheck = pkgs.runCommand "mosaic-scale-smoke" {
    nativeBuildInputs = [ pkgs.python3 ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/scales.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --randr ${pkgs.wlr-randr}/bin/wlr-randr \
      --probe ${layerProbe}/bin/layer-smoke \
      --report $out/scales.json
  '';
  verticalCheck = pkgs.runCommand "mosaic-vertical-smoke" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell \
      --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session \
      --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke \
      --grim ${pkgs.grim}/bin/grim \
      --screenshot $out/preview.png \
      --launcher-check \
      --wtype ${pkgs.wtype}/bin/wtype \
      --report $out/vertical.json
  '';
  menuChecks = lib.genAttrs [ "100" "125" "150" "200" ] (scale:
    pkgs.runCommand "mosaic-menu-${scale}" {
      nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
      FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
    } ''
      mkdir -p $out
      python3 ${src}/tests/platform/vertical.py \
        --labwc ${headlessLabwc}/bin/labwc \
        --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
        --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
        --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
        --dbusmenu --tray-fixture ${tools}/libexec/tray-fixture \
        --randr ${pkgs.wlr-randr}/bin/wlr-randr --wtype ${pkgs.wtype}/bin/wtype \
        --scale ${ { "100" = "1"; "125" = "1.25"; "150" = "1.5"; "200" = "2"; }.${scale}} \
        --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
    '');
  overflowCheck = pkgs.runCommand "mosaic-panel-overflow" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --overflow --randr ${pkgs.wlr-randr}/bin/wlr-randr --tray-fixture ${tools}/libexec/tray-fixture --wtype ${pkgs.wtype}/bin/wtype --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  calendarCheck = pkgs.runCommand "mosaic-panel-calendar" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --calendar --wtype ${pkgs.wtype}/bin/wtype --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  controlCenterCheck = pkgs.runCommand "mosaic-control-center" {
    nativeBuildInputs = [
      (pkgs.python3.withPackages (ps: [ ps.pygobject3 ]))
      pkgs.gobject-introspection pkgs.dbus pkgs.systemd
    ];
    buildInputs = [ pkgs.glib ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --atspi-registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --control-center --wtype ${pkgs.wtype}/bin/wtype --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  desktopBusCheck = kind: pkgs.runCommand "mosaic-${kind}" {
    nativeBuildInputs = [
      (pkgs.python3.withPackages (ps: [ ps.pygobject3 ]))
      pkgs.gobject-introspection pkgs.dbus pkgs.systemd
    ];
    buildInputs = [ pkgs.glib ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --atspi-registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --ctl ${tools}/bin/shellctl --probe ${layerProbe}/bin/layer-smoke \
      --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --wtype ${pkgs.wtype}/bin/wtype --randr ${pkgs.wlr-randr}/bin/wlr-randr \
      --${kind} --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  notificationsCheck = desktopBusCheck "notifications";
  notificationHistoryCheck = desktopBusCheck "notification-history";
  sessionActionsCheck = desktopBusCheck "session-actions";
  audioCheck = pkgs.runCommand "mosaic-audio-and-interrupt" {
    nativeBuildInputs = [ (pkgs.python3.withPackages (ps: [ ps.pygobject3 ])) pkgs.gobject-introspection pkgs.dbus pkgs.systemd ];
    buildInputs = [ pkgs.glib ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --atspi-registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --wtype ${pkgs.wtype}/bin/wtype \
      --pulseaudio ${pkgs.pulseaudio}/bin/pulseaudio --pactl ${pkgs.pulseaudio}/bin/pactl \
      --pacat ${pkgs.pulseaudio}/bin/pacat --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --interrupt-session --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  systemCheck = kind: pkgs.runCommand "mosaic-${kind}" {
    nativeBuildInputs = [ (pkgs.python3.withPackages (ps: [ ps.pygobject3 ])) pkgs.gobject-introspection pkgs.dbus pkgs.systemd ];
    buildInputs = [ pkgs.glib ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --atspi-registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --wtype ${pkgs.wtype}/bin/wtype \
      --${kind}-fixture ${tools}/libexec/${kind}-fixture --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  wifiCheck = systemCheck "wifi";
  bluetoothCheck = systemCheck "bluetooth";
  brightnessCheck = systemCheck "brightness";
  powerCheck = systemCheck "power";
  altTabCheck = pkgs.runCommand "mosaic-alt-tab" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/test_alt_tab_config.py
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --wtype ${pkgs.wtype}/bin/wtype \
      --alt-tab ${tools}/bin/mosaic-alt-tab --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  filesCheck = pkgs.runCommand "mosaic-files" {
    nativeBuildInputs = [
      (pkgs.python3.withPackages (ps: [ ps.pygobject3 ]))
      pkgs.gobject-introspection pkgs.dbus pkgs.systemd
    ];
    buildInputs = [ pkgs.gtk4 ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --ctl ${tools}/bin/shellctl --session ${tools}/bin/mosaic-session \
      --probe ${layerProbe}/bin/layer-smoke --wtype ${pkgs.wtype}/bin/wtype \
      --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --files ${tools}/bin/mosaic-files --mime-data ${pkgs.shared-mime-info}/share \
      --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  filesDndCheck = pkgs.runCommand "mosaic-files-dnd" {
    nativeBuildInputs = [
      (pkgs.python3.withPackages (ps: [ ps.pygobject3 ]))
      pkgs.gobject-introspection pkgs.dbus pkgs.systemd
    ];
    buildInputs = [ pkgs.gtk4 ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p "$out"
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --ctl ${tools}/bin/shellctl --probe ${layerProbe}/bin/layer-smoke \
      --files-dnd ${tools}/bin/mosaic-files --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --atspi-registry ${pkgs.at-spi2-core}/libexec/at-spi2-registryd \
      --wtype ${pkgs.wtype}/bin/wtype --grim ${pkgs.grim}/bin/grim --report "$out/files-dnd.json"
  '';
  cardsCheck = pkgs.runCommand "mosaic-dock-cards" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --cards --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  dockCloseCheck = pkgs.runCommand "mosaic-dock-close" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${forceHeadlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --ctl ${tools}/bin/shellctl --probe ${layerProbe}/bin/layer-smoke \
      --pointer ${pointerFixture}/bin/mosaic-pointer-fixture --wtype ${pkgs.wtype}/bin/wtype \
      --dock-close --task-manager ${tools}/bin/mosaic-task-manager \
      --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  edgeCheck = pkgs.runCommand "mosaic-dock-edges" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    for scale in 1 1.5; do
      mkdir -p "$out/$scale"
      python3 ${src}/tests/platform/vertical.py \
        --labwc ${headlessLabwc}/bin/labwc \
        --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
        --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
        --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
        --dock-edges --grim ${pkgs.grim}/bin/grim --randr ${pkgs.wlr-randr}/bin/wlr-randr \
        --scale "$scale" --report "$out/$scale/vertical.json"
    done
  '';
  dropCheck = pkgs.runCommand "mosaic-desktop-drop" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --drop-fixture ${tools}/libexec/desktop-drop-fixture --report $out/vertical.json
  '';
  trayRegistry = pkgs.runCommand "mosaic-tray-registry" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/tray_registry.py \
      --services ${tools}/bin/mosaic-services --ctl ${tools}/bin/shellctl \
      --fixture ${tools}/libexec/tray-fixture --report $out/registry.json
  '';
  trayChecks = lib.genAttrs [ "owned" "external" ] (mode:
    pkgs.runCommand "mosaic-tray-${mode}" {
      nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
      FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
    } ''
      mkdir -p $out
      python3 ${src}/tests/platform/vertical.py \
        --labwc ${headlessLabwc}/bin/labwc \
        --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
        --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
        --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
        --tray --tray-fixture ${tools}/libexec/tray-fixture \
        ${lib.optionalString (mode == "external") "--tray-external"} \
        --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
    '');
  monitorCheck = pkgs.runCommand "mosaic-monitors" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --randr ${pkgs.wlr-randr}/bin/wlr-randr \
      --pointer ${pointerFixture}/bin/mosaic-pointer-fixture --wtype ${pkgs.wtype}/bin/wtype \
      --grim ${pkgs.grim}/bin/grim --monitors --report $out/vertical.json
  '';
  trashCheck = pkgs.runCommand "mosaic-dock-trash" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
    GIO_EXTRA_MODULES = "${pkgs.gvfs}/lib/gio/modules";
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc \
      --shell ${tools}/bin/mosaic-shell --services ${tools}/bin/mosaic-services \
      --session ${tools}/bin/mosaic-session --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --wtype ${pkgs.wtype}/bin/wtype --gvfsd ${pkgs.gvfs}/libexec/gvfsd \
      --gio ${pkgs.glib.bin}/bin/gio --confirm-trash-delete \
      --files-trash ${tools}/bin/mosaic-files --grim ${pkgs.grim}/bin/grim --report $out/vertical.json
  '';
  pointerFixture = pkgs.rustPlatform.buildRustPackage {
    pname = "mosaic-pointer-fixture";
    version = "0.1.0";
    src = lib.cleanSourceWith {
      src = ../probes/pointer;
      filter = path: type: baseNameOf path != "target";
    };
    cargoLock.lockFile = ../probes/pointer/Cargo.lock;
    doCheck = false; # Exercised by real GTK/Wayland integration checks below.
  };
  dockChecks = lib.genAttrs [ "100" "125" "150" "200" ] (scale:
    pkgs.runCommand "mosaic-dock-${scale}" {
      nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
      FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
    } ''
      mkdir -p $out
      python3 ${src}/tests/platform/vertical.py \
        --labwc ${headlessLabwc}/bin/labwc \
        --shell ${tools}/bin/mosaic-shell \
        --services ${tools}/bin/mosaic-services \
        --session ${tools}/bin/mosaic-session \
        --ctl ${tools}/bin/shellctl \
        --probe ${layerProbe}/bin/layer-smoke \
        --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
        --randr ${pkgs.wlr-randr}/bin/wlr-randr \
        --scale ${ { "100" = "1"; "125" = "1.25"; "150" = "1.5"; "200" = "2"; }.${scale}} \
        --dock-behavior --grim ${pkgs.grim}/bin/grim \
        ${lib.optionalString (scale == "100") "--swaybg ${pkgs.swaybg}/bin/swaybg"} \
        --screenshot $out/preview-dark.png --report $out/vertical.json
    '');
  temperaturesCheck = pkgs.runCommand "mosaic-temperatures" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc --shell ${tools}/bin/mosaic-shell \
      --services ${tools}/bin/mosaic-services --session ${tools}/bin/mosaic-session \
      --ctl ${tools}/bin/shellctl --probe ${layerProbe}/bin/layer-smoke \
      --pointer ${pointerFixture}/bin/mosaic-pointer-fixture --grim ${pkgs.grim}/bin/grim \
      --temperatures --report $out/vertical.json
  '';
  desktopIconsCheck = pkgs.runCommand "mosaic-desktop-icons" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc --shell ${tools}/bin/mosaic-shell \
      --services ${tools}/bin/mosaic-services --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --pointer ${pointerFixture}/bin/mosaic-pointer-fixture \
      --wtype ${pkgs.wtype}/bin/wtype --grim ${pkgs.grim}/bin/grim \
      --desktop-icons --wl-copy ${pkgs.wl-clipboard}/bin/wl-copy --report $out/vertical.json
  '';
  wallpaperCheck = pkgs.runCommand "mosaic-wallpaper" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dbus pkgs.systemd ];
    FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
  } ''
    mkdir -p $out
    run_wallpaper() {
      python3 ${src}/tests/platform/vertical.py \
      --labwc ${headlessLabwc}/bin/labwc --shell ${tools}/bin/mosaic-shell \
      --services ${tools}/bin/mosaic-services --ctl ${tools}/bin/shellctl \
      --probe ${layerProbe}/bin/layer-smoke --grim ${pkgs.grim}/bin/grim \
      --swaybg ${pkgs.swaybg}/bin/swaybg --wallpaper "$@"
    }
    run_wallpaper --report $out/vertical.json
    run_wallpaper --wallpaper-video ${lib.getBin pkgs.ffmpeg-headless}/bin/ffmpeg --report $out/video.json
    run_wallpaper --wallpaper-video ${lib.getBin pkgs.ffmpeg-headless}/bin/ffmpeg --wallpaper-shared-video --report $out/shared-video.json
  '';
  isolationCheck = pkgs.runCommand "mosaic-session-isolation-fixtures" {
    nativeBuildInputs = [ pkgs.python3 ];
  } ''
    python3 -B ${src}/tests/platform/test_session_isolation.py
    python3 -B ${src}/tests/platform/test_notice_visuals.py
    mkdir -p "$out"
    printf '%s\n' '{"passed":true,"synthetic":true}' > "$out/isolation.json"
  '';
  results = name: checks:
    pkgs.linkFarm name (lib.mapAttrsToList (name: path: { inherit name path; }) checks);
  labwcSmoke = results "mosaic-labwc-smoke" {
    session = verticalCheck;
    files = filesCheck;
    desktop-drop = dropCheck;
    notifications = notificationsCheck;
    notification-history = notificationHistoryCheck;
    isolation = isolationCheck;
  };
  labwcDevices = results "mosaic-labwc-devices" {
    audio = audioCheck;
    wifi = wifiCheck;
    bluetooth = bluetoothCheck;
    brightness = brightnessCheck;
    power = powerCheck;
    isolation = isolationCheck;
  };

in {
  packages = {
    layer-smoke = layerProbe;
    labwc-headless = headlessLabwc;
    labwc-force-headless = forceHeadlessLabwc;
    labwc-previews = previewLabwc;
    labwc-smoke = labwcSmoke;
    labwc-devices = labwcDevices;
  };
  checks = { inherit tools; session-isolation = isolationCheck; layer-build = layerProbe; scales = scaleCheck; vertical = verticalCheck; monitors = monitorCheck; dock-cards = cardsCheck; dock-close = dockCloseCheck; dock-edges = edgeCheck; desktop-drop = dropCheck; desktop-icons = desktopIconsCheck; dock-trash = trashCheck; panel-calendar = calendarCheck; control-center = controlCenterCheck; notifications = notificationsCheck; notification-history = notificationHistoryCheck; session-actions = sessionActionsCheck; audio = audioCheck; wifi = wifiCheck; bluetooth = bluetoothCheck; brightness = brightnessCheck; power = powerCheck; temperatures = temperaturesCheck; alt-tab = altTabCheck; files = filesCheck; files-dnd = filesDndCheck; panel-overflow = overflowCheck; tray-registry = trayRegistry; }
        // { wallpaper = wallpaperCheck; }
        // lib.mapAttrs' (scale: check: lib.nameValuePair "dock-${scale}" check) dockChecks
        // lib.mapAttrs' (mode: check: lib.nameValuePair "tray-${mode}" check) trayChecks
        // lib.mapAttrs' (scale: check: lib.nameValuePair "menu-${scale}" check) menuChecks;
}
