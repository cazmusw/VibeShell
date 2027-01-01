# The CI checkout supplies the three exact pre-change navigation sources solely
# for a before/after comparison. No network lookups, user home or host compositor.
{ pkgs, src, labwc }:
let
  reference = "${src}/tests/platform/sidebar-reference";
  compare = builtins.pathExists (reference + "/rows.rs");
  pointerFixture = pkgs.rustPlatform.buildRustPackage {
    pname = "mosaic-pointer-fixture";
    version = "0.1.0";
    src = pkgs.lib.cleanSourceWith {
      src = ../probes/pointer;
      filter = path: type: baseNameOf path != "target";
    };
    cargoLock.lockFile = ../probes/pointer/Cargo.lock;
    doCheck = false;
  };
  fixture = pkgs.rustPlatform.buildRustPackage {
    pname = "mosaic-files-sidebar-fixture";
    version = "0.4.10";
    inherit src;
    cargoLock.lockFile = ../Cargo.lock;
    nativeBuildInputs = [ pkgs.pkg-config pkgs.jq ];
    buildInputs = [ pkgs.gtk4 pkgs.gtk4-layer-shell ];
    buildPhase = ''
      runHook preBuild
      set -o pipefail
      build_fixture() {
        cargo test --offline --locked --release --no-run -p mosaic-files --features desktop \
          --bin mosaic-files --message-format=json-render-diagnostics | jq -r \
          'select(.reason=="compiler-artifact" and .profile.test==true and .target.name=="mosaic-files" and .executable!=null) | .executable' > executables
        test "$(wc -l < executables)" -eq 1
        cp "$(cat executables)" "fixture-$1"
      }
      build_fixture after
    '' + pkgs.lib.optionalString compare ''
      # Git blob contents from exact b6296860 (not a recreated pre-change theme).
      echo '4f9f5f0324b906f1274bae500766a05d883ba75e5fe212571878ba5ece6eb58c  ${reference}/rows.rs' | sha256sum -c
      echo 'ce691f278b4cf0eee25d3e2244e44567ad8be77af86149025f13737e3ba729c2  ${reference}/tree.rs' | sha256sum -c
      echo 'd546d371576b231183d2de38cbcc90b1195236a3649a43a95ea902e7d6446eb5  ${reference}/explorer-sidebar.css' | sha256sum -c
      cp ${reference}/{rows,tree}.rs crates/mosaic-files/src/browser/places/
      cp ${reference}/explorer-sidebar.css crates/mosaic-files/src/
      touch crates/mosaic-files/src/browser/places/{rows,tree}.rs crates/mosaic-files/src/explorer-sidebar.css
      build_fixture before
    '' + ''
      runHook postBuild
    '';
    installPhase = ''mkdir -p $out/bin; install -m755 fixture-* $out/bin/'';
    doCheck = false; # Installed native GTK tests run in the test VM.
  };
  run = pkgs.writeShellScript "files-sidebar-private-seat" ''
    set -eu
    export PATH=/run/current-system/sw/bin
    python3 -B ${src}/tests/platform/files_sidebar_seat.py ${fixture}/bin/fixture-after /tmp/sidebar-frames ${pkgs.lib.optionalString compare "${fixture}/bin/fixture-before"}
  '';
  # Separate collection from verdict: a failed UI assertion must not destroy
  # its exact frames, geometry and Wayland evidence before CI can retrieve them.
  evidence = pkgs.testers.runNixOSTest {
    name = "mosaic-files-sidebar-geometry-evidence";
    requiredFeatures.kvm = false;
    qemu.forceAccel = false;
    nodes.machine = {
      users.users.mosaic = { isNormalUser = true; createHome = true; };
      virtualisation.memorySize = 2048;
      fonts.packages = [ pkgs.dejavu_fonts ];
      environment.systemPackages = [
        labwc pointerFixture pkgs.python3 pkgs.dbus pkgs.grim pkgs.wlr-randr
        pkgs.shared-mime-info pkgs.adwaita-icon-theme
      ];
    };
    testScript = ''
      machine.start()
      machine.wait_for_unit("multi-user.target")
      status, output = machine.execute("runuser -u mosaic -- ${run}", timeout=600)
      for line in output.splitlines():
        if line.startswith(("PASS sidebar ", "FAIL sidebar ", "GTK sidebar diagnostic ")): print(line, flush=True)
      machine.succeed("mkdir -p /tmp/sidebar-frames; printf '%s\\n' " + str(status) + " > /tmp/sidebar-frames/verdict")
      machine.copy_from_machine("/tmp/sidebar-frames")
    '';
  };
in pkgs.runCommand "mosaic-files-sidebar-geometry-gate"
  { passthru = { inherit evidence; }; } ''
    # This is the actual test. The evidence derivation does NOT certify a pass.
    test "$(cat ${evidence}/sidebar-frames/verdict)" = 0
    mkdir -p "$out"
    ln -s ${evidence}/sidebar-frames "$out/sidebar-frames"
  ''
