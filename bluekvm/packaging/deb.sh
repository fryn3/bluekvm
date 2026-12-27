#!/usr/bin/env bash
# Build a per-version Debian package without installing Rust packaging tools.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/../.."
if [[ $(dpkg --print-architecture) != amd64 ]]; then
    echo "This package targets amd64." >&2
    exit 1
fi
version=$(sed -n 's/^version = "\([0-9.]*\)"/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
if [[ $# -eq 0 ]]; then
    cargo build --locked --profile dist
    binary=target/dist/bluekvm
else
    binary=$1
fi
[[ -x $binary ]]
mkdir -p target/packages
work=$(mktemp -d "$PWD/target/packages/stage.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
pkg=bluekvm/packaging
install -Dm755 "$binary" "$work/usr/bin/bluekvm"
strip --strip-unneeded "$work/usr/bin/bluekvm"
install -Dm644 "$pkg/bluekvm.desktop" "$work/usr/share/applications/bluekvm.desktop"
install -Dm644 "$pkg/io.github.bluekvm.pair.policy" "$work/usr/share/polkit-1/actions/io.github.bluekvm.pair.policy"
install -Dm644 "$pkg/NOTICES.txt" "$work/usr/share/doc/bluekvm/copyright"
for icon in "$pkg"/icons/*.png; do
    name=$(basename "$icon" .png)
    install -Dm644 "$icon" "$work/usr/share/icons/hicolor/$name/apps/bluekvm.png"
done
install -Dm644 "$pkg/icons/bluekvm.svg" "$work/usr/share/icons/hicolor/scalable/apps/bluekvm.svg"
glibc=$(objdump -T "$work/usr/bin/bluekvm" | sed -n 's/.*(GLIBC_\([0-9.]*\)).*/\1/p' | sort -V | tail -1)
test -n "$glibc"
install -d -m755 "$work/DEBIAN"
cat > "$work/DEBIAN/control" <<EOF
Package: bluekvm
Version: $version
Architecture: amd64
Section: utils
Priority: optional
Maintainer: Mger Karapetyan <11610740+fryn3@users.noreply.github.com>
Homepage: https://github.com/fryn3/bluekvm
Installed-Size: $(du -sk "$work/usr" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1, libwayland-client0, libwayland-cursor0, libwayland-egl1, libegl1, libdecor-0-0, libxkbcommon0, libvulkan1, libudev1, libdbus-1-3, bluez, pkexec, libasound2t64 | libasound2
Description: Control a Mac from a Linux laptop
 Use HDMI capture for the picture and sound and Bluetooth for input.
 No software is required on the Mac.
EOF
chmod 755 "$work"
output="target/packages/bluekvm_${version}_amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$work" "$output"
test "$(dpkg-deb -f "$output" Version)" = "$version"
dpkg-deb -c "$output"
