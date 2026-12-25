#!/usr/bin/env bash
# Build a single-component package from the portable planner on a native Mac.
set -euo pipefail
version=${1:?Pass the release version}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
case "$(uname -m)" in
  arm64) platform=macos-aarch64 ;;
  x86_64) platform=macos-x86_64 ;;
  *) echo "Unsupported macOS architecture" >&2; exit 1 ;;
esac
binary="dist/jacaplan-$version-$platform"
lipo "$binary" -verify_arch "$(uname -m)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/root/JacaPlan.app"
icons="$work/JacaPlan.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
install -m 755 "$binary" "$app/Contents/MacOS/jacaplan"
info="$app/Contents/Info.plist"
cp packaging/Info.plist "$info"
plutil -insert CFBundleShortVersionString -string "$version" "$info"
plutil -insert CFBundleVersion -string "$version" "$info"
plutil -lint "$info"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/jacaplan.png --out "$icons/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" assets/jacaplan.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/JacaPlan.icns"
# Seal this copy only. The portable download retains its original bytes.
codesign --force --sign - "$app"
pkgbuild --analyze --root "$work/root" "$work/components.plist"
plutil -replace 0.BundleIsRelocatable -bool false "$work/components.plist"
pkgbuild --root "$work/root" --component-plist "$work/components.plist" \
    --install-location /Applications --identifier com.jacaplan.JacaPlan \
    --version "$version" "$binary.pkg"

# Inspect what Installer will unpack without modifying the runner's Applications.
pkgutil --expand-full "$binary.pkg" "$work/check"
installed="$work/check/Payload/JacaPlan.app"
test -x "$installed/Contents/MacOS/jacaplan"
test -s "$installed/Contents/Resources/JacaPlan.icns"
test "$(plutil -extract CFBundleShortVersionString raw "$installed/Contents/Info.plist")" = "$version"
codesign --verify --strict --verbose "$installed"
