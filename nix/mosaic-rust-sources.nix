# Typed literal paths relative to this pinned source. Keep their store context:
# do not discard a hash context or coerce a caller-supplied path into a fileset.
{
  updater = ../tools/mosaic-updater;
  protonLaunch = ../modules/compatibility/proton-launch-rs;
  windowsCatalog = ../modules/compatibility/windows-native;
}
