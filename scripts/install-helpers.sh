#!/usr/bin/env bash
# Install helper engines for enhanced cosmic-files (updater + storage cleaner)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$HOME/.local/bin" "$HOME/.config/cosmic-updater"

install -Dm755 "$SCRIPT_DIR/cosmic-app-updater" "$HOME/.local/bin/cosmic-app-updater"
install -Dm755 "$SCRIPT_DIR/deb-app-update" "$HOME/.local/bin/deb-app-update"
install -Dm755 "$SCRIPT_DIR/cosmic-storage-cleaner" "$HOME/.local/bin/cosmic-storage-cleaner"

if [ ! -f "$HOME/.config/cosmic-updater/github.json" ] && [ -f "$SCRIPT_DIR/github.example.json" ]; then
  install -Dm644 "$SCRIPT_DIR/github.example.json" "$HOME/.config/cosmic-updater/github.json"
  echo "已初始化 ~/.config/cosmic-updater/github.json"
fi

echo "✅ 配套引擎已安装至 ~/.local/bin/"
