#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN_SRC="$ROOT_DIR/target/release/nabu"
if [ -x "$ROOT_DIR/nabu" ]; then
    BIN_SRC="$ROOT_DIR/nabu"
fi
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_DIR/applications"
ICON_DIR="$DATA_DIR/icons/hicolor/scalable/apps"

if [ ! -x "$BIN_SRC" ] || [ "${1:-}" = "--rebuild" ]; then
    echo "Building nabu (release)..."
    cargo build --release -p nabu-app --manifest-path "$ROOT_DIR/Cargo.toml"
fi

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -Dm755 "$BIN_SRC" "$BIN_DIR/nabu"
install -Dm644 "$ROOT_DIR/packaging/linux/nabu.desktop" "$APP_DIR/nabu.desktop"
install -Dm644 "$ROOT_DIR/assets/icon.svg" "$ICON_DIR/nabu.svg"
sed -i "s|^Exec=nabu |Exec=\"$BIN_DIR/nabu\" |" "$APP_DIR/nabu.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed:"
echo "  binary:  $BIN_DIR/nabu"
echo "  desktop: $APP_DIR/nabu.desktop"
echo "  icon:    $ICON_DIR/nabu.svg"
echo ""
echo "Optional: open folders from other apps in Nabu Files:"
echo "  xdg-mime default nabu.desktop inode/directory"
