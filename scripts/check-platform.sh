#!/usr/bin/env bash
# Build the same opt-in Labwc fixtures locally and in CI.
set -euo pipefail

profile=${1:-smoke}
destination=${2:-platform-reports}
case "$profile" in
    smoke|devices|all) ;;
    *) printf 'Usage: %s [smoke|devices|all] [report-directory]\n' "$0" >&2; exit 2 ;;
esac
repo=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)

if [[ -e "$destination" && ! -d "$destination" ]]; then
    printf 'Report path is not a directory: %s\n' "$destination" >&2
    exit 2
fi
mkdir -p -- "$destination"
for name in smoke devices; do
    if [[ "$profile" == "$name" || "$profile" == all ]]; then
        if [[ -e "$destination/$name" || -L "$destination/$name" ]]; then
            printf 'Report already exists: %s/%s\n' "$destination" "$name" >&2
            exit 2
        fi
    fi
done

run_profile() {
    local name=$1 output
    output=$(nix build "$repo#labwc-$name" --no-link --no-write-lock-file \
        --print-build-logs --print-out-paths --max-jobs 1 --cores 2)
    if [[ ! -d "$output" ]]; then
        printf 'Nix did not return one report directory for %s\n' "$name" >&2
        exit 1
    fi
    cp -RL -- "$output" "$destination/$name"
    printf 'Labwc profile %s: %s/%s\n' "$name" "$destination" "$name"
}
case "$profile" in
    all) run_profile smoke; run_profile devices ;;
    *) run_profile "$profile" ;;
esac
