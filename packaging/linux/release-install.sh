#!/bin/sh
set -eu
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="$PREFIX/bin"
APP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor"
CONFIG_DIR="${CONFIG_DIR:-$HOME/.config/mesh-audio}"
STATE_DIR="${STATE_DIR:-$HOME/.local/state/mesh-audio}"
SYSTEMD_DIR="${SYSTEMD_USER_DIR:-$HOME/.config/systemd/user}"
DOC_DIR="$PREFIX/share/doc/mesh-audio"
APP_ID=io.github.mrfastwind.meshaudio
mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR/scalable/apps" "$ICON_DIR/512x512/apps" \
    "$CONFIG_DIR" "$STATE_DIR" "$SYSTEMD_DIR" "$DOC_DIR"
install -Dm755 "$DIR/mesh-audio-linux" "$BIN_DIR/mesh-audio-linux"
install -Dm755 "$DIR/mesh-audio-ui" "$BIN_DIR/mesh-audio-ui"
sed -e "s|@BIN_DIR@|$BIN_DIR|g" -e "s|@APP_ID@|$APP_ID|g" \
    "$DIR/io.github.mrfastwind.meshaudio.desktop.in" \
    > "$APP_DIR/$APP_ID.desktop"
chmod 644 "$APP_DIR/$APP_ID.desktop"
install -m644 "$DIR/meshaudio-icon.svg" "$ICON_DIR/scalable/apps/$APP_ID.svg"
install -m644 "$DIR/meshaudio-icon.png" "$ICON_DIR/512x512/apps/$APP_ID.png"
if [ ! -f "$CONFIG_DIR/mesh-audio.env" ]; then
    install -m644 "$DIR/mesh-audio.env" "$CONFIG_DIR/mesh-audio.env"
fi
sed -e "s|@BIN_DIR@|$BIN_DIR|g" -e "s|@STATE_DIR@|$STATE_DIR|g" \
    -e "s|@ENV_FILE@|$CONFIG_DIR/mesh-audio.env|g" \
    "$DIR/mesh-audio.service.in" > "$SYSTEMD_DIR/mesh-audio.service"
chmod 644 "$SYSTEMD_DIR/mesh-audio.service"
install -m644 "$DIR/LICENSE" "$DOC_DIR/LICENSE"
install -m644 "$DIR/DISCLAIMER.md" "$DOC_DIR/DISCLAIMER.md"
install -m644 "$DIR/README.md" "$DOC_DIR/README.md"
echo "Installed MeshAudio to $PREFIX"
if [ "${ENABLE_SERVICE:-1}" = "1" ] && command -v systemctl >/dev/null 2>&1 \
        && systemctl --user show-environment >/dev/null 2>&1; then
    systemctl --user daemon-reload
    systemctl --user enable --now mesh-audio.service
    echo "Enabled mesh-audio.service"
fi
