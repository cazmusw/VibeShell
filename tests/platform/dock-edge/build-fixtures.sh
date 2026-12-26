#!/bin/sh
# Use an existing empty disposable directory, e.g. out=$(mktemp -d).
set -eu
out=$(realpath "${1:?fixture output directory required}")
if [ ! -d "$out" ] || [ -n "$(ls -A "$out")" ]; then
  echo "fixture output must be an existing empty directory" >&2; exit 2
fi
root=$(CDPATH= cd -- "$(dirname "$0")/../../.." && pwd)
cc=${CC:-cc}
ws=${WAYLAND_SCANNER:-wayland-scanner}
edge="$root/protocol/mosaic-dock-edge-v1.xml"
lock="$(pkg-config --variable=pkgdatadir wayland-protocols)/staging/ext-session-lock/ext-session-lock-v1.xml"
for name in edge lock; do
  case $name in edge) xml=$edge;; lock) xml=$lock;; esac
  "$ws" client-header "$xml" "$out/$name-client.h"
  "$ws" private-code "$xml" "$out/$name-proto.c"
done
test="$root/tests/platform/dock-edge"
for name in band peer; do
  "$cc" -std=c11 -O0 -Wall -Wextra -Werror -I"$root/integrations/labwc-dock-edge" \
    "$test/$name.c" -o "$out/$name-check"
done
# pkg-config produces the argument vector for the installed development libraries.
"$cc" -std=c11 -O0 -Wall -Wextra -Werror -I"$out" "$test/probe.c" "$out/edge-proto.c" \
  $(pkg-config --cflags --libs gtk4-layer-shell-0 gtk4 wayland-client) -o "$out/edge-probe"
"$cc" -std=c11 -O0 -Wall -Wextra -Werror -I"$out" "$test/lock.c" "$out/lock-proto.c" \
  $(pkg-config --cflags --libs wayland-client) -o "$out/edge-lock"
