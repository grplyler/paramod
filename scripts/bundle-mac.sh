#!/usr/bin/env bash
# Build paramod.app and a DMG in out/release/ for the Mac this runs on.
#   ./scripts/bundle-mac.sh
#   SIGN_ID="Developer ID Application: ..." ./scripts/bundle-mac.sh   sign with a real certificate
# Without SIGN_ID the app is ad-hoc signed, so macOS blocks the first launch of a downloaded copy.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --no-deps --format-version 1 --locked |
  python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="pm-app"))')
arch=$(uname -m)
out=out/release
stage=$out/dmg
app=$stage/paramod.app
dmg=$out/paramod-$version-macos-$arch.dmg

# Build liblzma in. Otherwise lzma-sys links whatever Homebrew or MacPorts copy it finds here, and
# the app crashes on Macs that don't have it.
export LZMA_API_STATIC=1
cargo build --release --locked -p pm-app --bin paramod

if otool -L target/release/paramod | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/)'; then
  echo "error: the libraries above are not part of macOS" >&2
  exit 1
fi

rm -rf "$stage" "$dmg"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/paramod "$app/Contents/MacOS/paramod"
strip "$app/Contents/MacOS/paramod"
cp LICENSE NOTICE "$app/Contents/Resources/"
python3 scripts/third_party_licenses.py > "$app/Contents/Resources/THIRD_PARTY_LICENSES.txt"
minos=$(otool -l target/release/paramod | awk '/minos/{print $2; exit}')

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>paramod</string>
  <key>CFBundleDisplayName</key><string>paramod</string>
  <key>CFBundleIdentifier</key><string>io.github.grplyler.paramod</string>
  <key>CFBundleExecutable</key><string>paramod</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$minos</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright 2026 Ryan Plyler. Apache License 2.0.</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

if [[ -n "${SIGN_ID:-}" ]]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$app"
else
  codesign --force --sign - "$app"
fi
codesign --verify --strict --verbose=2 "$app"

git archive HEAD examples | tar -x -C "$stage"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname "paramod $version" -srcfolder "$stage" -format UDZO "$dmg"
shasum -a 256 "$dmg"
