#!/bin/bash
# Gives another server of the cluster the records of this one: its worker then brings the layers from the pool that both
# share, and gives its own machines what the records say. Run it after each change, a withdrawal above all.
#
# Usage:
#   share-records.sh USER@HOST...    (a user who may use sudo there)

set -euo pipefail

[ $# -gt 0 ] || { echo "usage: $0 USER@HOST..." >&2; exit 2; }
for server in "$@"; do
    # A withdrawal that is not in its record yet is noted beside the records, in this server's memory: not to be copied.
    rsync -a --delete --exclude withdrawn --exclude '*.new' --rsync-path "sudo rsync" \
        /var/lib/virtax/worker/kinship/ "${server}:/var/lib/virtax/worker/kinship/"
done
