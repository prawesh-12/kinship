#!/bin/bash
# Sync kinship records to a second worker server (not tested on single-node lab).
#
# Usage:
#   share-records.sh <user@host>

set -euo pipefail

if [ $# -ne 1 ]; then
    echo "Usage: $0 <user@host>" >&2
    exit 2
fi

SERVER="$1"
rsync -a --delete /var/lib/virtax/worker/kinship/ "${SERVER}:/var/lib/virtax/worker/kinship/"
echo "Synced kinship records to ${SERVER}"
