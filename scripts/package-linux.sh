#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
PKG_SRC="$ROOT/desktop/packaging/linux"
BIN="$DIST/bypass-tunnel-linux-x64"

if [[ ! -f "$BIN" ]]; then
  echo "Missing binary: $BIN" >&2
  exit 1
fi

VERSION="${1:-}"
if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/.*appVersion[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/core/cmd/bypassd/config.go" | head -n1)"
fi
if [[ -z "$VERSION" ]]; then
  echo "Could not determine version" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# --- 1. Portable installer archive (.tar.gz with install.sh / uninstall.sh) ---
TAR_NAME="bypass-tunnel-linux-x64"
TAR_DIR="$WORK/$TAR_NAME"
mkdir -p "$TAR_DIR"
install -m755 "$BIN" "$TAR_DIR/bypass-tunnel"
install -m755 "$PKG_SRC/install.sh" "$TAR_DIR/install.sh"
install -m755 "$PKG_SRC/uninstall.sh" "$TAR_DIR/uninstall.sh"
install -m644 "$PKG_SRC/bypass-tunnel.desktop" "$TAR_DIR/bypass-tunnel.desktop"
install -m644 "$PKG_SRC/bypass-tunnel.svg" "$TAR_DIR/bypass-tunnel.svg"

cat > "$TAR_DIR/README.txt" <<'EOF'
Bypass Tunnel for Linux (x86_64)

System install (to /usr/local/bin + desktop entry + icon):
  ./install.sh

User install (to ~/.local/bin, no root required):
  ./install.sh --user

Uninstall:
  ./uninstall.sh
  ./uninstall.sh --user
EOF

rm -f "$DIST/bypass-tunnel-linux-x64.tar.gz"
tar -C "$WORK" --format=gnu --owner=0 --group=0 --numeric-owner -cf - "$TAR_NAME" \
  | gzip -n > "$DIST/bypass-tunnel-linux-x64.tar.gz"

# --- 2. Debian package (.deb) built with ar + tar + gzip ---
DEB_WORK="$WORK/deb"
DATA_DIR="$DEB_WORK/data"
CTRL_DIR="$DEB_WORK/control"
mkdir -p \
  "$DATA_DIR/usr/bin" \
  "$DATA_DIR/usr/share/applications" \
  "$DATA_DIR/usr/share/icons/hicolor/scalable/apps" \
  "$CTRL_DIR"

install -m755 "$BIN" "$DATA_DIR/usr/bin/bypass-tunnel"
install -m644 "$PKG_SRC/bypass-tunnel.desktop" "$DATA_DIR/usr/share/applications/bypass-tunnel.desktop"
install -m644 "$PKG_SRC/bypass-tunnel.svg" "$DATA_DIR/usr/share/icons/hicolor/scalable/apps/bypass-tunnel.svg"

INSTALLED_SIZE="$(du -sk "$DATA_DIR" | awk '{print $1}')"

cat > "$CTRL_DIR/control" <<EOF
Package: bypass-tunnel
Version: ${VERSION}
Section: net
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_SIZE}
Maintainer: Korsany <https://github.com/Korsany/bypass-tunnel>
Depends: libc6, libgcc-s1, libfontconfig1, libfreetype6
Recommends: curl, policykit-1 | pkexec
Homepage: https://github.com/Korsany/bypass-tunnel
Description: DPI and AmneziaWG bypass tunnel desktop client
 Single-binary GUI and embedded bypass daemon for Linux x86_64.
 Supports AmneziaWG profiles, ciadpi DPI bypass, split routing, and tray icon.
EOF

cat > "$CTRL_DIR/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
  fi
fi
exit 0
EOF
chmod 0755 "$CTRL_DIR/postinst"

cat > "$CTRL_DIR/postrm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
  fi
fi
exit 0
EOF
chmod 0755 "$CTRL_DIR/postrm"

(
  cd "$DATA_DIR"
  find . -type f | sort | sed 's|^\./||' | while IFS= read -r f; do
    md5sum "$f"
  done
) > "$CTRL_DIR/md5sums"
chmod 0644 "$CTRL_DIR/md5sums"

printf '2.0\n' > "$DEB_WORK/debian-binary"
tar -C "$CTRL_DIR" --format=gnu --owner=0 --group=0 --numeric-owner -cf - . \
  | gzip -n > "$DEB_WORK/control.tar.gz"
tar -C "$DATA_DIR" --format=gnu --owner=0 --group=0 --numeric-owner -cf - . \
  | gzip -n > "$DEB_WORK/data.tar.gz"

DEB_OUT="$DIST/bypass-tunnel_${VERSION}_amd64.deb"
rm -f "$DEB_OUT"
ar rcs "$DEB_OUT" \
  "$DEB_WORK/debian-binary" \
  "$DEB_WORK/control.tar.gz" \
  "$DEB_WORK/data.tar.gz"

ls -lh "$DIST/bypass-tunnel-linux-x64.tar.gz" "$DEB_OUT"
