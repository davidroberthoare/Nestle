#!/usr/bin/env bash
# Build a .deb of Nestle (amd64) into dist/. Usage: packaging/build-deb.sh
set -euo pipefail
cd "$(dirname "$0")/.."
VER=$(grep -m1 '^version' rust/Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
ARCH=$(dpkg --print-architecture)
ROOT=$(mktemp -d)
PKG="$ROOT/nestle_${VER}_${ARCH}"
(cd rust && cargo build --release -p nestle-app -p nestle-cli)
install -Dm755 rust/target/release/nestle-app "$PKG/usr/bin/nestle-app"
install -Dm755 rust/target/release/nestle "$PKG/usr/bin/nestle"
strip --strip-unneeded "$PKG/usr/bin/nestle-app" "$PKG/usr/bin/nestle"
install -Dm644 packaging/nestle.desktop "$PKG/usr/share/applications/nestle.desktop"
(cd rust && NESTLE_ICON_OUT="$ROOT/icon.png" cargo test --release -q -p nestle-app dump_icon >/dev/null)
install -Dm644 "$ROOT/icon.png" "$PKG/usr/share/icons/hicolor/256x256/apps/nestle.png"
install -Dm644 README.md "$PKG/usr/share/doc/nestle/README.md"
SIZE=$(du -sk "$PKG/usr" | cut -f1)
mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<CTL
Package: nestle
Version: $VER
Section: graphics
Priority: optional
Architecture: $ARCH
Installed-Size: $SIZE
Depends: libc6, libgcc-s1
Recommends: libgl1, libxkbcommon0, libwayland-client0, libx11-6, libxcursor1, libxrandr2, libxi6, xdg-desktop-portal | zenity, pkexec | policykit-1
Maintainer: Nestle <noreply@example.com>
Description: Bent-lamination table planner
 Draw one side profile, slice it into plywood layers and nest the parts onto
 sheets with as little waste as possible. Includes a GUI (nestle-app) and a
 headless CLI (nestle).
CTL
mkdir -p dist
dpkg-deb --root-owner-group --build "$PKG" "dist/nestle_${VER}_${ARCH}.deb"
rm -rf "$ROOT"
echo "dist/nestle_${VER}_${ARCH}.deb"
