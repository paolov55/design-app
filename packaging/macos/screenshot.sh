#!/usr/bin/env bash
# Installs Tandem from the dmg in dist/, starts it with the example design and
# takes a picture of its window. Fails if the app does not open a window or does
# not stay open. Meant for CI: it replaces /Applications/Tandem.app.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
out="$root/dist/screenshots"
mkdir -p "$out"

if [[ -z ${CI:-} ]]; then
  echo "Only for CI: this overwrites /Applications/Tandem.app" >&2
  exit 1
fi

mount=$(mktemp -d)
hdiutil attach dist/*.dmg -nobrowse -quiet -mountpoint "$mount"
rm -rf /Applications/Tandem.app
ditto "$mount/Tandem.app" /Applications/Tandem.app
hdiutil detach "$mount" -quiet

open -n --stdout "$out/macos-output.txt" --stderr "$out/macos-errors.txt" \
  /Applications/Tandem.app --args --sample

binary=/Applications/Tandem.app/Contents/MacOS/tandem
pid=
for _ in $(seq 1 30); do
  pid=$(pgrep -f "$binary" | head -n 1 || true)
  [[ -n $pid ]] && break
  sleep 1
done
sleep 20

if [[ -z $pid ]] || ! kill -0 "$pid" 2>/dev/null; then
  cat "$out/macos-errors.txt" >&2 || true
  find ~/Library/Logs/DiagnosticReports -name 'tandem*' -exec head -n 60 {} \; >&2 || true
  echo "FAILED: Tandem is not running" >&2
  exit 1
fi
trap 'kill "$pid" 2>/dev/null || true' EXIT

window=$(swift - "$pid" <<'SWIFT'
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
for window in windows
where window[kCGWindowOwnerPID as String] as? Int == pid
  && window[kCGWindowLayer as String] as? Int == 0
{
    print(window[kCGWindowNumber as String]!)
    break
}
SWIFT
)
cat "$out/macos-errors.txt" || true
if [[ -z $window ]]; then
  screencapture -x "$out/macos-screen.png"
  echo "FAILED: Tandem is running but has no window" >&2
  exit 1
fi
screencapture -x -o -l "$window" "$out/macos.png"
sips -g pixelWidth -g pixelHeight "$out/macos.png"
