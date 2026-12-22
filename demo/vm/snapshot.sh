#!/bin/bash
# Manage VM disk snapshots. Stops and restarts the VM for save/back.
#
# Usage:
#   snapshot.sh list
#   snapshot.sh save <name>
#   snapshot.sh back <name>

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
VM_DIR="${LAB:-$HOME/kinship/vm}"
DISK_FILE="${VM_DIR}/disk.qcow2"
PID_FILE="${VM_DIR}/pid"

action="${1:-}"
name="${2:-}"

if [ "$action" = "list" ]; then
    exec qemu-img snapshot -U -l "$DISK_FILE"
fi

if [ "$action" != "save" ] && [ "$action" != "back" ]; then
    echo "Usage: $0 save|back|list [name]" >&2
    exit 1
fi

if [ -z "$name" ]; then
    echo "Error: snapshot name is required for '$action'." >&2
    exit 1
fi

# Cleanly shut down the VM before modifying snapshots.
if [ -f "$PID_FILE" ]; then
    vm_pid="$(cat "$PID_FILE")"
    if kill -0 "$vm_pid" 2>/dev/null; then
        "${SCRIPT_DIR}/kin" 'sudo poweroff' || true
        for _ in $(seq 60); do
            if ! kill -0 "$vm_pid" 2>/dev/null; then
                break
            fi
            sleep 1
        done
    fi
fi

case "$action" in
    save) qemu-img snapshot -c "$name" "$DISK_FILE" ;;
    back) qemu-img snapshot -a "$name" "$DISK_FILE" ;;
esac

exec "${SCRIPT_DIR}/start.sh"
