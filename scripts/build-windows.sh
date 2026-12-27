#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/dist/windows"
WINTUN_VER="0.14.1"
WINTUN_URL="https://www.wintun.net/builds/wintun-${WINTUN_VER}.zip"

command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 || {
  echo "Нужен mingw-w64-gcc: sudo pacman -S --needed mingw-w64-gcc" >&2
  exit 1
}

export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
mkdir -p "$OUT"

echo "==> Go: bypassd.exe (windows/amd64, CGO + ciadpi, no console)"
(
  cd "$ROOT/core"
  GOOS=windows GOARCH=amd64 CGO_ENABLED=1 \
    CC=x86_64-w64-mingw32-gcc \
    go build -trimpath -ldflags="-s -w -H=windowsgui" \
    -o "$OUT/bypassd.exe" ./cmd/bypassd
)

if [[ ! -f "$OUT/wintun.dll" ]]; then
  echo "==> Downloading wintun.dll v${WINTUN_VER}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "$WINTUN_URL" -o "$tmp/wintun.zip"
  unzip -q -j "$tmp/wintun.zip" "wintun/bin/amd64/wintun.dll" -d "$OUT"
fi

echo "==> Rust: single-file bypass-gui.exe (x86_64-pc-windows-gnu, embed-windows)"
rustup target add x86_64-pc-windows-gnu >/dev/null 2>&1 || true
(
  cd "$ROOT/desktop/gui"
  cargo build --release --target x86_64-pc-windows-gnu --features embed-windows
  cp target/x86_64-pc-windows-gnu/release/bypass-gui.exe "$ROOT/dist/bypass-gui.exe"
)

ls -lh "$ROOT/dist/bypass-gui.exe"
