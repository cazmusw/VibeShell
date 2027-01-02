{ rustPlatform, runtimeShell }:
rustPlatform.buildRustPackage {
  pname = "mosaic-proton-launch";
  version = "0.1.0";
  src = ./.;
  cargoLock.lockFile = ./Cargo.lock;
  doCheck = true;
  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    t="$TMPDIR/native-launch-smoke"
    mkdir -p "$t"
    printf '#!%s\n%s\n' '${runtimeShell}' 'while [ "$1" != -- ]; do shift; done; shift; exec "$@"' > "$t/scoper"
    printf '#!%s\n%s\n' '${runtimeShell}' '[ "$1" = --no-new-privs ] && [ "$2" = -- ] || exit 91; shift 2; exec "$@"' > "$t/priv"
    printf '#!%s\n%s\n' '${runtimeShell}' 'exit 3' > "$t/status"
    printf '#!%s\n%s\n' '${runtimeShell}' '[ "$PWD" = "$EXPECTED" ] && [ "$1" = "$EXPECTED/test Ω.exe" ] && [ -d "$WINEPREFIX" ] && printf ok > "$EXPECTED/result"' > "$t/runner"
    chmod 0700 "$t/"{scoper,priv,status,runner}
    touch "$t/test Ω.exe"
    EXPECTED="$t" PATH=/no-interpreters XDG_DATA_HOME="$t/data" "$out/bin/mosaic-proton-launch" \
      "$t/priv" "$t/runner" /fixture/ge-proton "$t/scoper" "$t/status" -- "$t/test Ω.exe"
    test "$(cat "$t/result")" = ok
    runHook postInstallCheck
  '';
}
