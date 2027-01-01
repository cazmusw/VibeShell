# The packaged archive worker needs real user/PID/network namespaces. Exercise
# them inside a disposable NixOS guest, not by weakening the worker in a Nix
# builder. The guest has neither a user's HOME nor a host Wayland seat.
{ pkgs, src, desktop, labwc, large ? false }:
let
  pointer = pkgs.rustPlatform.buildRustPackage {
    pname = "mosaic-pointer-fixture";
    version = "0.1.0";
    src = pkgs.lib.cleanSourceWith {
      src = ../probes/pointer;
      filter = path: type: baseNameOf path != "target";
    };
    cargoLock.lockFile = ../probes/pointer/Cargo.lock;
    doCheck = false;
  };
  pairPython = pkgs.python3.withPackages (ps: [ ps.pygobject3 ]);
  exercise = pkgs.writeShellScript "mosaic-classic-fixture" ''
    set -eu
    export PATH=/run/current-system/sw/bin
    locale=$1 theme=$2 size=$3 scale=$4 engine=$5
    parent=$(mktemp -d)
    export MOSAIC_TEST_ARCHIVE_SIZE="$size" MOSAIC_TEST_ARCHIVE_SCALE="$scale" MOSAIC_TEST_ARCHIVE_ENGINE="$engine"
    python3 -B ${src}/tests/platform/archive_window_smoke.py "$parent" ${desktop}/bin/mosaic-archive "$locale" "$theme"
    # Only images of this guest's synthetic archive; no session/private bus dumps.
    dst="/tmp/classic-$locale-$theme-$size-$scale"
    mkdir "$dst"
    cp "$parent"/mosaic-archive-smoke-*/archive-loaded.png "$dst/archive-loaded.png"
    cp "$parent"/mosaic-archive-smoke-*/window.png "$dst/window.png"
    (cd "$dst"; sha256sum archive-loaded.png window.png > SHA256SUMS)
  '';
in pkgs.testers.runNixOSTest {
  name = if large then "mosaic-archive-large-drop" else "mosaic-archive-classic";
  requiredFeatures.kvm = false; # KVM when present, QEMU TCG otherwise.
  qemu.forceAccel = false;
  nodes.machine = {
    users.users.mosaic = { isNormalUser = true; createHome = true; };
    virtualisation.memorySize = 2048;
    virtualisation.diskSize = pkgs.lib.mkIf large (14 * 1024);
    fonts.packages = [ pkgs.dejavu_fonts ];
    environment.systemPackages = [
      desktop labwc pkgs.python3 pkgs.dbus pkgs.glib pkgs.at-spi2-core
      pkgs.grim pkgs.wtype pkgs.wlr-randr pkgs.wl-clipboard pkgs.bubblewrap
      pkgs.shared-mime-info pkgs.adwaita-icon-theme
    ];
  };
  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")
    for language, theme, size, scale, engine in ([] if ${if large then "True" else "False"} else [
        ("ru", "light", "1128x749", "1", "0"),
        ("en", "dark", "640x600", "2", "1"),
    ]):
        label = f"classic-{language}-{theme}-{size}-{scale}"
        with subtest(label):
            output = machine.succeed(f"runuser -u mosaic -- ${exercise} {language} {theme} {size} {scale} {engine}")
            for line in output.splitlines():
                if line.startswith(("PASS", "GTK ", "Functional checks complete", "comment backend")):
                    print(line[:480], flush=True)
            machine.copy_from_machine(f"/tmp/{label}")
    with subtest("two packaged applications: real bidirectional Wayland drag"):
        machine.succeed("runuser -u mosaic -- ${pairPython}/bin/python3 -B ${src}/tests/platform/archive_files_wayland.py ${desktop}/bin/mosaic-archive ${desktop}/bin/mosaic-files ${pointer}/bin/mosaic-pointer-fixture ${pkgs.at-spi2-core}/libexec/at-spi2-registryd /tmp/archive-pair ${pkgs.lib.optionalString large "large"}", timeout=${if large then "3000" else "360"})
        machine.copy_from_machine("/tmp/archive-pair")
  '';
}
