{ pkgs, src, desktop, layerProbe, labwc }:
let
  python = pkgs.python3.withPackages (ps: [ ps.pygobject3 ]);
  live = import ./wallpaper-live.nix { inherit pkgs; };
  ffmpeg = "${pkgs.lib.getBin pkgs.ffmpeg-headless}/bin/ffmpeg";
  paths = pkgs.lib.makeBinPath [ pkgs.coreutils pkgs.dbus pkgs.glib pkgs.systemd labwc pkgs.grim pkgs.bubblewrap pkgs.util-linux pkgs.gnugrep ];
in pkgs.writeShellScriptBin "mosaic-verify-desktop" ''
  set -eu
  if [ "$#" -ne 0 ]; then echo "Usage: mosaic-verify-desktop" >&2; exit 2; fi
  export PATH="${paths}:$PATH"
  # All writable session data lives under a private, short Unix-socket directory.
  work=$(mktemp -d /tmp/mosaic-verify.XXXXXXXX)
  echo "Isolated reports: $work"
  py="${python}/bin/python3"
  checks="${src}/tests/platform"
  "$py" "$checks/modernization_check.py" "${desktop}" --output "$work/desktop" \
      --session-fixture-python "$py" --ffmpeg "${ffmpeg}" --at-spi "${pkgs.at-spi2-core}"
  "$py" "$checks/settings_display_guard.py" --settings "${desktop}/bin/mosaic-settings" --wlr-randr "${pkgs.wlr-randr}/bin/wlr-randr"
  "$py" "$checks/wallpaper_live.py" "${live}/bin/mosaic-wallpaper-live"
  "$py" "$checks/vertical.py" --labwc "${labwc}/bin/labwc" --shell "${desktop}/bin/mosaic-shell" \
      --services "${desktop}/bin/mosaic-services" --ctl "${desktop}/bin/shellctl" --probe "${layerProbe}/bin/layer-smoke" \
      --grim "${pkgs.grim}/bin/grim" --randr "${pkgs.wlr-randr}/bin/wlr-randr" --wallpaper \
      --wallpaper-video "${ffmpeg}" --wallpaper-live "${live}/bin/mosaic-wallpaper-live" \
      --wallpaper-test-pulse-bin "${pkgs.pulseaudio}/bin" --report "$work/vertical.json"
  echo "Verified. Report: $work/vertical.json"
''
