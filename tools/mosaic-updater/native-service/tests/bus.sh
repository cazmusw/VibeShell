#!/usr/bin/env bash
# No system bus, root, Polkit mock or system activation.
set -eu
[ "$(id -u)" != 0 ]
export SVC="$1"
dbus-run-session -- bash -euc '
"$SVC" & daemon=$!
trap "kill $daemon" EXIT
gdbus wait --session --timeout 8 org.mosaic.Updater1
object=/org/mosaic/Updater1
for method in Prepare Apply Cancel GetStatus GetSummary; do
  gdbus introspect --session --dest org.mosaic.Updater1 --object-path "$object" | grep -q "$method("
done
gdbus call --session --dest org.mosaic.Updater1 --object-path "$object" --method org.mosaic.Updater1.GetSummary | grep -q trust-unavailable
gdbus call --session --dest org.mosaic.Updater1 --object-path "$object" --method org.mosaic.Updater1.Prepare "[]" | grep -q invalid-actions
gdbus call --session --dest org.mosaic.Updater1 --object-path "$object" --method org.mosaic.Updater1.Apply unknown | grep -q unknown-plan
'

