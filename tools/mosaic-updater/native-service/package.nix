{ lib, rustPlatform, acceptanceVM ? false }:
# Explicit opt-in; callers decide separately whether to register the bus service.
rustPlatform.buildRustPackage {
  pname = "mosaic-updater-service" + lib.optionalString acceptanceVM "-acceptance-vm";
  buildFeatures = lib.optional acceptanceVM "acceptance-vm";
  checkFeatures = lib.optional acceptanceVM "acceptance-vm";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ./. ../native ];
  };
  cargoRoot = "native-service";
  buildAndTestSubdir = "native-service";
  cargoLock.lockFile = ./Cargo.lock;
  postInstall = ''
    install -Dm644 ${./data/org.mosaic.Updater1.conf} "$out/share/dbus-1/system.d/org.mosaic.Updater1.conf"
    install -Dm644 ${./data/org.mosaic.updater.policy} "$out/share/polkit-1/actions/org.mosaic.updater.policy"
    mkdir -p "$out/lib/systemd/system" "$out/share/dbus-1/system-services"
    substitute ${if acceptanceVM then ./data/mosaic-updater-acceptance.service.in else ./data/mosaic-updater.service.in} "$out/lib/systemd/system/mosaic-updater.service" --replace-fail '@out@' "$out"
    substitute ${./data/org.mosaic.Updater1.service.in} "$out/share/dbus-1/system-services/org.mosaic.Updater1.service" --replace-fail '@out@' "$out"
  '';
  meta.platforms = lib.platforms.linux;
}

