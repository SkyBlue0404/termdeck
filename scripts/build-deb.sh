#!/usr/bin/env bash
# Build a Debian package for the current tree.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(dpkg --print-architecture)
ROOT=target/debroot

cargo build --release

rm -rf "$ROOT"
install -Dm755 target/release/termdeck "$ROOT/usr/bin/termdeck"
install -Dm644 data/io.github.termdeck.TermDeck.desktop \
  "$ROOT/usr/share/applications/io.github.termdeck.TermDeck.desktop"
install -Dm644 data/io.github.termdeck.TermDeck.svg \
  "$ROOT/usr/share/icons/hicolor/scalable/apps/io.github.termdeck.TermDeck.svg"

mkdir -p "$ROOT/DEBIAN"
cat > "$ROOT/DEBIAN/control" <<EOF
Package: termdeck
Version: $VERSION
Architecture: $ARCH
Maintainer: SkyBlue0404
Depends: libgtk-4-1, libadwaita-1-0, libvte-2.91-gtk4-0, libsecret-1-0
Section: net
Priority: optional
Description: Terminal-first remote workspace
 A GTK4 workspace that keeps an SSH or local shell in the main area, preset
 command buttons below it, and a local and remote file dock on the left.
EOF

mkdir -p target/deb
dpkg-deb --build --root-owner-group "$ROOT" "target/deb/termdeck_${VERSION}_${ARCH}.deb"
echo "Built target/deb/termdeck_${VERSION}_${ARCH}.deb"
