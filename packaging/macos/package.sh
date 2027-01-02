#!/usr/bin/env bash
# Builds Kinwell Design.app (Apple silicon + Intel) and a .dmg in dist/. Runs on macOS.
#
# Without any variables the app is ad-hoc signed: fine on the Mac that built it,
# blocked by Gatekeeper after a download. For a real release set
#   MACOS_SIGN_IDENTITY  "Developer ID Application: Name (TEAMID)"
# and, to notarize as well,
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD
# See docs/SIGNING.md.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

targets=(aarch64-apple-darwin x86_64-apple-darwin)
identity=${MACOS_SIGN_IDENTITY:--}
dist="$root/dist"
app="$dist/Kinwell Design.app"

# "path+file:///…/tandem-app#0.1.0" or "…#tandem-app@0.1.0"
version=$(cargo pkgid -p tandem-app | sed 's/.*[#@]//')
target_dir=$(cargo metadata --no-deps --format-version 1 |
  sed 's/.*"target_directory":"\([^"]*\)".*/\1/')

binaries=()
for target in "${targets[@]}"; do
  # SKIP_BUILD=1 packages what is already built (the release workflow does this).
  if [[ -z ${SKIP_BUILD:-} ]]; then
    cargo build --release --locked --target "$target" -p tandem-app
  fi
  binaries+=("$target_dir/$target/release/kinwell-design")
done

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create "${binaries[@]}" -output "$app/Contents/MacOS/kinwell-design"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist >"$app/Contents/Info.plist"
cp crates/tandem-icons/app-icon/kinwell.icns \
  crates/tandem-icons/app-icon/kinwell-document.icns "$app/Contents/Resources/"
printf 'APPL????' >"$app/Contents/PkgInfo"
mkdir "$app/Contents/Resources/licenses"
while read -r as from; do
  [[ -z $as || $as == '#'* ]] || cp "$from" "$app/Contents/Resources/licenses/$as"
done <packaging/licenses.txt
python3 packaging/third-party.py "${targets[@]/#/--target=}" \
  --out "$app/Contents/Resources/licenses/Third-party-licenses.txt"
plutil -lint "$app/Contents/Info.plist"

if [[ $identity == - ]]; then
  codesign --force --sign - "$app"
else
  codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

notarize=false
if [[ $identity != - && -n ${APPLE_ID:-} && -n ${APPLE_TEAM_ID:-} && -n ${APPLE_APP_PASSWORD:-} ]]; then
  notarize=true
fi

submit() {
  local result
  result=$(xcrun notarytool submit "$1" --wait --output-format json \
    --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD")
  echo "$result"
  # notarytool can exit 0 for a rejected submission.
  if ! grep -q '"status" *: *"Accepted"' <<<"$result"; then
    echo "Notarization failed. Details: xcrun notarytool log <id> ..." >&2
    exit 1
  fi
}

if $notarize; then
  # Staple the app itself so that a copy dragged out of the dmg opens offline.
  ditto -c -k --keepParent "$app" "$dist/notarize.zip"
  submit "$dist/notarize.zip"
  rm "$dist/notarize.zip"
  xcrun stapler staple "$app"
fi

dmg="$dist/KinwellDesign-$version-macos-universal.dmg"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/Kinwell Design.app"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
# hdiutil fails now and then with "Resource busy" on CI machines.
for attempt in 1 2 3; do
  hdiutil create -volname "Kinwell Design" -srcfolder "$stage" -ov -format UDZO "$dmg" && break
  [[ $attempt == 3 ]] && exit 1
  sleep 5
done

if [[ $identity != - ]]; then
  codesign --force --timestamp --sign "$identity" "$dmg"
fi
if $notarize; then
  submit "$dmg"
  xcrun stapler staple "$dmg"
fi

echo "$dmg"
if [[ $identity == - ]]; then
  echo "Note: ad-hoc signed and not notarized."
fi
