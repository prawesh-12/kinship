#!/bin/bash
# prepare-kernel.sh <virtax checkout> [release]
# Unpacks a stock Ubuntu kernel into the folder where worker/kernel/try/stock expects it. It needs no root and installs
# nothing. Ubuntu 26.04 needs this, because virtax's own script does not recognize the name of its common headers
# package.
set -euo pipefail
repo=$(cd "$1" && pwd)
release=${2:-$(apt-cache search --names-only '^linux-image-unsigned-7\.0\.0-[0-9]+-generic$' | sed -n 's/^linux-image-unsigned-\([^ ]*\) .*/\1/p' | sort -V | tail -n 1)}
tree=$repo/target/virtax-try/stock/$release
if [ ! -f "$tree/vmlinuz" ]; then
    mkdir -p "$tree/debs" "$tree/root"
    (cd "$tree/debs" && apt-get download "linux-image-unsigned-$release" "linux-headers-$release" "linux-headers-${release%-generic}") >&2
    for package in "$tree"/debs/*.deb; do dpkg-deb -x "$package" "$tree/root"; done
    ln -sfn "root/usr/src/linux-headers-$release" "$tree/linux"
    ln -sfn "root/boot/vmlinuz-$release" "$tree/vmlinuz"
fi
[ "$(cat "$tree/linux/include/config/kernel.release")" = "$release" ]
echo "$release"
