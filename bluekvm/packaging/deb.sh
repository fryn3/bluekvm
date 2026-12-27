#!/usr/bin/env bash
# Let cargo-packager stage the package, then let dpkg-deb write the archive.
# Version 0.11 uses the real UID and GID, which can exceed the six-digit ar fields
# for domain accounts. --root-owner-group keeps those fields valid.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."
cargo packager --formats deb
packages=../target/packages
tree=$(ls -d "$packages"/.cargo-packager/deb/bluekvm_*)
stage="$packages/deb-root"
rm -rf "$stage"
mkdir -p "$stage/DEBIAN"
cp -a "$tree/data/." "$stage/"
cp "$tree/control/control" "$tree/control/md5sums" "$stage/DEBIAN/"
rm -f "$packages"/bluekvm_*.deb
dpkg-deb --root-owner-group -Zxz --build "$stage" "$packages/"
rm -rf "$stage"
ls -la "$packages"/bluekvm_*.deb
