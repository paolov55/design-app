#!/usr/bin/env bash
# Checks on a real Mac that a document opened through macOS reaches the app,
# both when the app has to start and when it is already running. Uses a small
# probe app in place of Tandem, with Tandem's own Info.plist, so no GPU or window
# is needed.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

cargo build --locked -p tandem-macos-open --example open_probe
target_dir=$(cargo metadata --no-deps --format-version 1 |
  sed 's/.*"target_directory":"\([^"]*\)".*/\1/')

work=$(mktemp -d)
app="$work/TandemProbe.app"
trap 'pkill -f "$app/Contents/MacOS/" || true; rm -rf "$work"' EXIT

mkdir -p "$app/Contents/MacOS"
cp "$target_dir/debug/examples/open_probe" "$app/Contents/MacOS/tandem"
# Its own identifier, so it never gets confused with an installed Tandem.
sed -e 's/@VERSION@/0.0.0/g' -e 's/app\.tandem\./app.tandem.probe./g' \
  packaging/macos/Info.plist >"$app/Contents/Info.plist"
codesign --force --sign - "$app"

wait_for() {
  for _ in $(seq 1 100); do
    [[ -f $1 ]] && return 0
    sleep 0.2
  done
  echo "FAILED: $2" >&2
  exit 1
}

echo '{}' >"$work/first.tandem"
echo '{}' >"$work/second design é.tandem"

open -a "$app" "$work/first.tandem"
wait_for "$work/first.tandem.received" "file not delivered when starting the app"
echo "ok: delivered on start"

open -a "$app" "$work/second design é.tandem"
wait_for "$work/second design é.tandem.received" "file not delivered to the running app"
echo "ok: delivered to the running app"
