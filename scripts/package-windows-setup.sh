#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
PKG="$ROOT/desktop/packaging/windows"
MSI="$DIST/bypass-tunnel-windows-x64.msi"
OUT="$DIST/bypass-tunnel-windows-x64-setup.exe"

command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 || {
  echo "Нужен x86_64-w64-mingw32-gcc" >&2
  exit 1
}
command -v x86_64-w64-mingw32-windres >/dev/null 2>&1 || {
  echo "Нужен x86_64-w64-mingw32-windres" >&2
  exit 1
}
if [[ ! -f "$MSI" ]]; then
  echo "Missing MSI: $MSI" >&2
  exit 1
fi

VERSION="${1:-}"
if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/.*appVersion[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/core/cmd/bypassd/config.go" | head -n1)"
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cat > "$WORK/setup.manifest" <<EOF
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
      version="${VERSION}.0"
      processorArchitecture="amd64"
      name="BypassTunnel.Setup"
      type="win32"/>
  <description>Bypass Tunnel Installer</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
EOF

cat > "$WORK/setup.rc" <<EOF
1 24 "$WORK/setup.manifest"
1 ICON "$PKG/bypass-tunnel.ico"
101 RCDATA "$MSI"
EOF

x86_64-w64-mingw32-windres -O coff -i "$WORK/setup.rc" -o "$WORK/setup-res.o"
x86_64-w64-mingw32-gcc -O2 -s -municode -mwindows \
  "$PKG/setup.c" "$WORK/setup-res.o" -o "$OUT"

ls -lh "$OUT"
