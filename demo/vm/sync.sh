#!/bin/bash
# Sync the local virtax working tree to the lab VM (preserving build artifacts in the VM).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
VM_DIR="${LAB:-$HOME/kinship/vm}"
REPO_ROOT="${SCRIPT_DIR}/../../.."

rsync -a --delete \
    --exclude target \
    --exclude '*.ko' \
    --exclude node_modules \
    --exclude .git/ \
    -e "ssh -F ${VM_DIR}/ssh_config" \
    "${REPO_ROOT}/" \
    kin:virtax/
