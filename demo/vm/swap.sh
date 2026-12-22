#!/bin/bash
# Swap our built host module, worker, and vmm in place of the released ones (or back).
# All virtax machines must be hibernated or stopped before running this script.
# Overwrites the DKMS-installed module file so DKMS AUTOINSTALL does not replace it.
#
# Usage:
#   swap.sh ours|release

set -euo pipefail

action="${1:-}"
if [ "$action" != "ours" ] && [ "$action" != "release" ]; then
    echo "Usage: $0 ours|release" >&2
    exit 1
fi

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/../../.."
BACKUP_DIR="$HOME/release"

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

sudo systemctl stop virtax-worker virtax-storage
sleep 2
if lsmod | grep -q '^virtax_host '; then
    sudo rmmod virtax_host
fi

case "$action" in
    ours)
        sudo install target/release/virtax-worker target/release/virtax-vmm /usr/local/bin/
        case "$module_dest" in
            *.ko.zst)
                zstd -q -f -19 target/release/virtax_host.ko -o /tmp/virtax_host.ko.zst
                sudo install -m 644 /tmp/virtax_host.ko.zst "$module_dest"
                ;;
            *.ko.xz)
                xz -c --check=crc32 target/release/virtax_host.ko > /tmp/virtax_host.ko.xz
                sudo install -m 644 /tmp/virtax_host.ko.xz "$module_dest"
                ;;
            *.ko)
                sudo install -m 644 target/release/virtax_host.ko "$module_dest"
                ;;
            *)
                echo "Error: unsupported module path format: ${module_dest}" >&2
                exit 1
                ;;
        esac
        ;;
    release)
        sudo install "${BACKUP_DIR}/virtax-worker" "${BACKUP_DIR}/virtax-vmm" /usr/local/bin/
        sudo install -m 644 "${BACKUP_DIR}/module" "$module_dest"
        ;;
esac

sudo depmod
sudo update-initramfs -u -k "$(uname -r)"
sudo systemctl start virtax-storage virtax-worker
sleep 5

echo "module: $(modinfo -n virtax_host), interface $(cat /sys/module/virtax_host/parameters/abi)"
vx node list
