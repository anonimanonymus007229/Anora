#!/bin/sh
# Installs Anora for this user: the program in ~/.local/bin, plus a menu entry and icon.
set -e
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
install -m 755 anora ~/.local/bin/anora
install -m 644 anora.png ~/.local/share/icons/hicolor/512x512/apps/anora.png
install -m 644 anora.desktop ~/.local/share/applications/anora.desktop
echo "Anora is installed. Open it from your app menu, or run: ~/.local/bin/anora"
