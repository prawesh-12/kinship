#!/bin/bash
# Swap the built host module, worker, and vmm in place of the released ones (or back).
# All virtax machines must be hibernated or stopped before running this script.
# Overwrites the DKMS-installed module file so DKMS AUTOINSTALL does not replace it.
#
# Usage:
#   swap.sh built|release

set -euo pipefail

action="${1:-}"
if [ "$action" != "built" ] && [ "$action" != "release" ]; then
    echo "Usage: $0 built|release" >&2
    exit 1
fi

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/../../.."
BACKUP_DIR="$HOME/release"

newest="$(basename "$(find /lib/modules -maxdepth 1 -name '*-generic' | sort -V | tail -1)")"
if [ "$newest" != "$(uname -r)" ]; then
    echo "Error: Linux $newest is installed, and $(uname -r) runs. The module is for the one that runs, so restart first, and build again." >&2
    exit 1
fi

cd "$REPO_ROOT"
mkdir -p "$BACKUP_DIR"

awake="$(vx machine list --json | jq -r '[.. | objects | select(.phase? == "running" or .phase? == "paused") | .id] | join(" ")')"
if [ -n "$awake" ]; then
    echo "Error: machines are still awake: ${awake}" >&2
    exit 1
fi

# On the first run, back up the original binaries and record the module path.
if [ ! -f "${BACKUP_DIR}/virtax-worker" ]; then
    cp /usr/local/bin/virtax-worker /usr/local/bin/virtax-vmm "${BACKUP_DIR}/"
    modinfo -n virtax_host > "${BACKUP_DIR}/module-path"
    cp "$(cat "${BACKUP_DIR}/module-path")" "${BACKUP_DIR}/module"
    dkms status > "${BACKUP_DIR}/dkms-status" 2>&1 || true
fi

module_dest="$(cat "${BACKUP_DIR}/module-path")"

case "$action" in
    built) from="target/release" module="$REPO_ROOT/target/release/virtax_host.ko" ;;
    release) from="$BACKUP_DIR" module="${BACKUP_DIR}/module" ;;
esac

if [[ "$(modinfo -F vermagic "$module")" != "$(uname -r) "* ]]; then
    echo "Error: $module is for Linux $(modinfo -F vermagic "$module" | cut -d' ' -f1), and $(uname -r) runs: build it again." >&2
    exit 1
fi

# The module as it is to lie on the disk: the built one is packed as the released one was.
packed="$(mktemp)"
trap 'rm -f "$packed"' EXIT
case "$action:$module_dest" in
    release:*) cp "$module" "$packed" ;;
    built:*.ko.zst) zstd -q -f -19 "$module" -o "$packed" ;;
    built:*.ko.xz) xz -c --check=crc32 "$module" > "$packed" ;;
    built:*.ko) cp "$module" "$packed" ;;
    *)
        echo "Error: unsupported module path format: ${module_dest}" >&2
        exit 1
        ;;
esac

sudo systemctl stop virtax-worker virtax-storage
sleep 2
sudo install "$from/virtax-worker" "$from/virtax-vmm" /usr/local/bin/

if ! cmp -s "$packed" "$module_dest"; then
    if lsmod | grep -q '^virtax_host '; then
        sudo rmmod virtax_host
    fi
    sudo install -m 644 "$packed" "$module_dest"
    sudo depmod
    sudo update-initramfs -u -k "$(uname -r)"
fi

sudo systemctl start virtax-storage virtax-worker
sleep 5

echo "module: $(modinfo -n virtax_host), interface $(cat /sys/module/virtax_host/parameters/abi)"
vx node list
