#!/usr/bin/env bash
# Run from the repository root with the matching portable build in dist/.
set -euo pipefail
version=${1:?Pass the release version}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
arch=$(dpkg --print-architecture)
case "$arch" in
  amd64) platform=linux-x86_64 ;;
  arm64) platform=linux-aarch64 ;;
  *) echo "Unsupported Debian architecture: $arch" >&2; exit 1 ;;
esac
binary="dist/jacaplan-$version-$platform"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/pkg"
desktop-file-validate packaging/jacaplan.desktop
install -Dm755 "$binary" "$root/usr/bin/jacaplan"
install -Dm644 assets/jacaplan.png "$root/usr/share/icons/hicolor/256x256/apps/jacaplan.png"
install -Dm644 packaging/jacaplan.desktop "$root/usr/share/applications/jacaplan.desktop"
install -Dm644 packaging/jacaplan.xml "$root/usr/share/mime/packages/jacaplan.xml"
install -Dm644 LICENSE-MIT "$root/usr/share/doc/jacaplan/copyright"

# Include both the actual ABI requirements and libraries loaded at runtime.
mkdir "$work/debian" "$root/DEBIAN"
printf 'Source: jacaplan\n\nPackage: jacaplan\nArchitecture: any\n' > "$work/debian/control"
deps=$(cd "$work" && dpkg-shlibdeps -O pkg/usr/bin/jacaplan | sed -n 's/^shlibs:Depends=//p')
test -n "$deps"
cat > "$root/DEBIAN/control" <<CONTROL
Package: jacaplan
Version: $version
Architecture: $arch
Maintainer: Ryan Marple <Ryan6338@users.noreply.github.com>
Section: utils
Priority: optional
Homepage: https://jacaplan.com/
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $deps, libegl1, libgl1, libwayland-client0, libwayland-cursor0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxinerama1, libxkbcommon-x11-0, shared-mime-info, hicolor-icon-theme
Recommends: xdg-desktop-portal, desktop-file-utils, pkexec | policykit-1
Description: Offline project planning with Gantt charts
 Plan schedules, link tasks, manage resources and track project costs.
CONTROL
dpkg-deb --build --root-owner-group "$root" "$binary.deb"
test "$(dpkg-deb -f "$binary.deb" Architecture)" = "$arch"
test "$(dpkg-deb -f "$binary.deb" Version)" = "$version"
dpkg-deb --extract "$binary.deb" "$work/check"
diff -r "$root/usr" "$work/check/usr"
test -x "$work/check/usr/bin/jacaplan"
XDG_DATA_HOME="$work/check/usr/share" update-mime-database "$work/check/usr/share/mime"
grep -F 'application/x-jacaplan:*.jplan' "$work/check/usr/share/mime/globs"
update-desktop-database "$work/check/usr/share/applications"
grep -F 'application/x-jacaplan=jacaplan.desktop;' "$work/check/usr/share/applications/mimeinfo.cache"
