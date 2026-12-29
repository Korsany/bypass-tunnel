#!/bin/sh
set -eu

USER_MODE=0
for arg in "$@"; do
  case "$arg" in
    --user) USER_MODE=1 ;;
    -h|--help)
      echo "Usage: ./uninstall.sh [--user]"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 1
      ;;
  esac
done

if [ "$USER_MODE" -eq 1 ]; then
  BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
  rm -f \
    "$BIN_DIR/bypass-tunnel" \
    "$DATA_DIR/applications/bypass-tunnel.desktop" \
    "$DATA_DIR/icons/hicolor/scalable/apps/bypass-tunnel.svg"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$DATA_DIR/applications" 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "$DATA_DIR/icons/hicolor" 2>/dev/null || true
  fi
  echo "Removed user installation of Bypass Tunnel."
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
  $SUDO rm -f \
    /usr/local/bin/bypass-tunnel \
    /usr/share/applications/bypass-tunnel.desktop \
    /usr/share/icons/hicolor/scalable/apps/bypass-tunnel.svg
  if command -v update-desktop-database >/dev/null 2>&1; then
    $SUDO update-desktop-database -q /usr/share/applications 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    $SUDO gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor 2>/dev/null || true
  fi
  echo "Removed system installation of Bypass Tunnel."
fi
