#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
EXE="$DIST/bypass-tunnel-windows-x64.exe"
WXS="$ROOT/desktop/packaging/windows/bypass-tunnel.wxs"
ICON="$ROOT/desktop/packaging/windows/bypass-tunnel.ico"

command -v wixl >/dev/null 2>&1 || {
  echo "Нужен msitools (wixl): sudo pacman -S --needed msitools" >&2
  exit 1
}

if [[ ! -f "$EXE" ]]; then
  echo "Missing binary: $EXE" >&2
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

# MSI ProductVersion requires numeric major.minor.build (0-255.0-255.0-65535)
MSI_VER="$VERSION"
OUT="$DIST/bypass-tunnel-windows-x64.msi"
rm -f "$OUT"

wixl -a x64 \
  -D ProductVersion="$MSI_VER" \
  -D ExePath="$EXE" \
  -D IconPath="$ICON" \
  -o "$OUT" \
  "$WXS"

ls -lh "$OUT"
