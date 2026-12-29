#!/bin/sh
set -eu

USER_MODE=0
for arg in "$@"; do
  case "$arg" in
    --user) USER_MODE=1 ;;
    -h|--help)
      echo "Usage: ./install.sh [--user]"
      echo "  (default)  System install into /usr/local/bin (uses sudo if needed)"
      echo "  --user     User install into ~/.local/bin (no root needed)"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
BIN_SRC="$SCRIPT_DIR/bypass-tunnel"
DESKTOP_SRC="$SCRIPT_DIR/bypass-tunnel.desktop"
ICON_SRC="$SCRIPT_DIR/bypass-tunnel.svg"

if [ ! -f "$BIN_SRC" ] || [ ! -f "$DESKTOP_SRC" ] || [ ! -f "$ICON_SRC" ]; then
  echo "Missing package files next to install.sh" >&2
  exit 1
fi

refresh_caches() {
  apps_dir="$1"
  icon_root="$2"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$apps_dir" 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "$icon_root" 2>/dev/null || true
  fi
}

if [ "$USER_MODE" -eq 1 ]; then
  BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
  APPS_DIR="$DATA_DIR/applications"
  ICON_DIR="$DATA_DIR/icons/hicolor/scalable/apps"

  install -Dm755 "$BIN_SRC" "$BIN_DIR/bypass-tunnel"
  install -Dm644 "$ICON_SRC" "$ICON_DIR/bypass-tunnel.svg"
  install -Dm644 "$DESKTOP_SRC" "$APPS_DIR/bypass-tunnel.desktop"
  sed -i "s|^Exec=bypass-tunnel$|Exec=$BIN_DIR/bypass-tunnel|" "$APPS_DIR/bypass-tunnel.desktop"
  refresh_caches "$APPS_DIR" "$DATA_DIR/icons/hicolor"

  echo "Installed Bypass Tunnel for current user:"
  echo "  Binary:  $BIN_DIR/bypass-tunnel"
  echo "  Desktop: $APPS_DIR/bypass-tunnel.desktop"
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "Note: add $BIN_DIR to PATH to run 'bypass-tunnel' from terminal." ;;
  esac
else
  SUDO=""
  if [ "$(id -u)" -ne 0 ]; then
    if command -v sudo >/dev/null 2>&1; then
      SUDO="sudo"
    else
      echo "Run as root or pass --user" >&2
      exit 1
    fi
  fi

  $SUDO install -Dm755 "$BIN_SRC" /usr/local/bin/bypass-tunnel
  $SUDO install -Dm644 "$ICON_SRC" /usr/share/icons/hicolor/scalable/apps/bypass-tunnel.svg
  $SUDO install -Dm644 "$DESKTOP_SRC" /usr/share/applications/bypass-tunnel.desktop
  if command -v update-desktop-database >/dev/null 2>&1; then
    $SUDO update-desktop-database -q /usr/share/applications 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    $SUDO gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
  fi

  echo "Installed Bypass Tunnel system-wide:"
  echo "  Binary:  /usr/local/bin/bypass-tunnel"
  echo "  Desktop: /usr/share/applications/bypass-tunnel.desktop"
fi
