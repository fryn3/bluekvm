#!/usr/bin/env bash
# Build the Debian package and install it with apt (requires sudo).
# Includes the CLI, application and desktop shortcuts, and the pairing policy.
# See docs/setup.md for dependencies.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export PATH="$HOME/.cargo/bin:$PATH"

command -v cargo >/dev/null || { echo "Install Rust from https://rustup.rs" >&2; exit 1; }
missing=()
for p in cmake nasm libwayland-dev libegl-dev libdecor-0-dev libdbus-1-dev libudev-dev libxkbcommon-dev libasound2-dev libclang-dev build-essential pkg-config; do
  dpkg -s "$p" >/dev/null 2>&1 || missing+=("$p")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "Install build dependencies with sudo apt install ${missing[*]}" >&2
  exit 1
fi
command -v cargo-packager >/dev/null || cargo install cargo-packager --locked

bluekvm/packaging/deb.sh
sudo apt install -y --reinstall "$(ls -t "$PWD"/target/packages/bluekvm_*_amd64.deb | head -1)"

# Remove obsolete Python launchers that would shadow the packaged application.
apps=~/.local/share/applications/bluekvm.desktop
if grep -qs '\.venv/' "$apps"; then rm -f "$apps"; fi
for link in ~/.local/bin/bluekvm ~/.local/bin/bluekvm-python; do
  case "$(readlink "$link" 2>/dev/null)" in *.venv/*) rm -f "$link" ;; esac
done

# GNOME requires executable and trusted desktop shortcuts.
desktop=$(xdg-user-dir DESKTOP 2>/dev/null || echo ~/Desktop)
if [ -d "$desktop" ]; then
  install -m 755 /usr/share/applications/bluekvm.desktop "$desktop/bluekvm.desktop"
  gio set "$desktop/bluekvm.desktop" metadata::trusted true 2>/dev/null || true
fi
echo "Installed bluekvm $(dpkg-query -W -f='${Version}' bluekvm). Launch bluekvm to start setup."
