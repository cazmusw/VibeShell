# Optional managed Rust Windows candidate. Not a replacement for the
# installed Windows service until actual Wine/Proton and migration parity is proven.
{ lib, rustPlatform, sqlite, pkg-config, python3, systemd, legacyWindows }:
rustPlatform.buildRustPackage {
  pname = "mosaic-windows-catalog";
  version = "0.1.0";
  # Keep the sibling Rust engine inside the source root, without bringing
  # the rest of the compatibility module or any private checkout artefacts.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ./Cargo.toml ./Cargo.lock ./src ./tests
      ../proton-launch-rs/Cargo.toml ../proton-launch-rs/src
    ];
  };
  sourceRoot = "source/windows-native";
  cargoLock.lockFile = ./Cargo.lock;
  MOSAIC_WINDOWS_SYSTEMCTL = "${systemd}/bin/systemctl";
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ sqlite ];
  nativeCheckInputs = [ python3 ];
  nativeInstallCheckInputs = [ python3 ];
  # Python is test-only. Run the independent legacy reader against disposable
  # fixtures, never using a user's application database or downloaded files.
  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    mkdir -p "$TMPDIR/parity/windows-native/tests"
    cp -R ${legacyWindows} "$TMPDIR/parity/windows"
    cp tests/{parity,fixtures,formats,downloads,lifecycle,maintenance,managed_launch}.py "$TMPDIR/parity/windows-native/tests/"
    python3 -B "$TMPDIR/parity/windows-native/tests/parity.py" "$out/bin/mosaic-windows-catalog"
    python3 -B "$TMPDIR/parity/windows-native/tests/formats.py" "$out/bin/mosaic-windows-catalog"
    python3 -B "$TMPDIR/parity/windows-native/tests/downloads.py" "$out/bin/mosaic-windows-catalog"
    python3 -B "$TMPDIR/parity/windows-native/tests/lifecycle.py" "$out/bin/mosaic-windows-catalog"
    python3 -B "$TMPDIR/parity/windows-native/tests/managed_launch.py" "$out/bin/mosaic-windows-catalog"
    # Maintenance performs real, fail-closed systemd checks in the installed
    # binary. Compile a separate test artifact with an exact fixture provider;
    # no runtime override or fake system bus can be selected in the package.
    rustc --edition=2021 tests/scope-fixture.rs -o "$TMPDIR/mosaic-scope-fixture"
    grep -aFq -- "${systemd}/bin/systemctl" "$out/bin/mosaic-windows-catalog"
    if grep -aFq -- "$TMPDIR/mosaic-scope-fixture" "$out/bin/mosaic-windows-catalog"; then
      echo "Installed catalog must not contain the test provider" >&2
      exit 1
    fi
    sha256sum "$out/bin/mosaic-windows-catalog" > "$TMPDIR/installed-catalog.sha256"
    MOSAIC_WINDOWS_SYSTEMCTL="$TMPDIR/mosaic-scope-fixture" CARGO_TARGET_DIR="$TMPDIR/maintenance-fixture-target" \
      cargo build --locked --offline --release --bin mosaic-windows-catalog --message-format=json > "$TMPDIR/maintenance-build.jsonl"
    fixtureBinary=$(python3 -c 'import json,sys; print(next(x["executable"] for x in map(json.loads,open(sys.argv[1])) if x.get("reason")=="compiler-artifact" and x.get("executable") and x["target"]["name"]=="mosaic-windows-catalog"))' "$TMPDIR/maintenance-build.jsonl")
    test "$fixtureBinary" != "$out/bin/mosaic-windows-catalog"
    grep -aFq -- "$TMPDIR/mosaic-scope-fixture" "$fixtureBinary"
    python3 -B "$TMPDIR/parity/windows-native/tests/maintenance.py" "$fixtureBinary"
    sha256sum -c "$TMPDIR/installed-catalog.sha256"
    runHook postInstallCheck
  '';
  meta.platforms = lib.platforms.linux;
}
