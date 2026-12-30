#!/bin/bash
# Copies this server's improvement records to other servers of the cluster. The worker there then loads the layers from
# the shared pool and updates its own machines. Run this after every change, and always after a withdrawal.
#
# Usage:
#   share-records.sh USER@HOST...    (the user needs sudo rights there)

set -euo pipefail

[ $# -gt 0 ] || { echo "usage: $0 USER@HOST..." >&2; exit 2; }
for server in "$@"; do
    # Withdrawals that are not in their record yet are noted in this server's memory, next to the records. Do not copy
    # them.
    rsync -a --delete --exclude withdrawn --exclude '*.new' --rsync-path "sudo rsync" \
        /var/lib/virtax/worker/kinship/ "${server}:/var/lib/virtax/worker/kinship/"
done
