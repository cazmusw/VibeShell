# The packaged application and its private GTK stress fixture run as a normal
# user in a disposable guest. Do not monitor, signal or modify the CI host.
{ pkgs, src, desktop, labwc }:
let
  stress = pkgs.rustPlatform.buildRustPackage {
    pname = "mosaic-task-manager-gui-fixture";
    version = "0.4.10";
    inherit src;
    cargoLock.lockFile = ../Cargo.lock;
    nativeBuildInputs = [ pkgs.pkg-config pkgs.jq ];
    buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell ];
    buildPhase = ''
      runHook preBuild
      rustc --edition=2024 tests/platform/task_manager_heat_contrast.rs -o check-task-heat
      ./check-task-heat
      set -o pipefail
      cargo test --offline --locked --release --no-run -p mosaic-task-manager \
        --features desktop --bin mosaic-task-manager --message-format=json-render-diagnostics \
        | jq -r 'select(.reason == "compiler-artifact" and .profile.test == true and .target.name == "mosaic-task-manager" and .executable != null) | .executable' > executables
      test "$(wc -l < executables)" -eq 1
      test -x "$(cat executables)"
      runHook postBuild
    '';
    installPhase = ''
      install -Dm755 "$(cat executables)" "$out/bin/mosaic-task-manager-fixture"
    '';
    doCheck = false; # The GTK fixture must run on the private graphical seat below.
  };
  exercise = pkgs.writeShellScript "mosaic-task-manager-guest-exercise" ''
    set -eu
    export PATH=/run/current-system/sw/bin
    export MOSAIC_TEST_THEME="$2" MOSAIC_TEST_TASK_SCALE="$3"
    export MOSAIC_TEST_REGISTRY="${pkgs.at-spi2-core}/libexec/at-spi2-registryd"
    private=$(mktemp -d)
    # A short disposable socket path; no personal HOME, session bus or mount tree.
    python3 -B ${src}/tests/platform/task_manager_workbench_smoke.py \
      "$private" ${desktop}/bin/mosaic-task-manager "$1" ${stress}/bin/mosaic-task-manager-fixture
    dst="/tmp/tm-$1-$2-$3"
    mkdir "$dst"
    for file in processes details performance; do
      cp "$private"/tm-smoke-*/"$file.png" "$dst/$file.png"
    done
    cp "$private"/tm-smoke-*/ui-report.json "$dst/ui-report.json"
    # Private accessibility trees, windows, bus addresses and raw logs stay in the guest.
    (cd "$dst"; sha256sum processes.png details.png performance.png ui-report.json > SHA256SUMS)
  '';
in pkgs.testers.runNixOSTest {
  name = "mosaic-task-manager-workbench";
  requiredFeatures.kvm = false;
  qemu.forceAccel = false;
  nodes.machine = {
    users.users.mosaic = { isNormalUser = true; createHome = true; };
    virtualisation.memorySize = 3072;
    virtualisation.cores = 2;
    fonts.packages = [ pkgs.dejavu_fonts ];
    environment.systemPackages = [
      desktop labwc pkgs.python3 pkgs.dbus pkgs.glib pkgs.at-spi2-core
      pkgs.grim pkgs.wtype pkgs.wlr-randr pkgs.bubblewrap
      pkgs.shared-mime-info pkgs.adwaita-icon-theme
    ];
  };
  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")
    for language, theme, scale in [("ru", "light", "1"), ("en", "dark", "2")]:
        label = f"tm-{language}-{theme}-{scale}"
        with subtest(label):
            output = machine.succeed(f"runuser -u mosaic -- ${exercise} {language} {theme} {scale}")
            for line in output.splitlines():
                if line.startswith(("PASS", "PROFILE")):
                    print(line[:480], flush=True)
            machine.copy_from_machine(f"/tmp/{label}")
  '';
}
