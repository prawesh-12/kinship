#!/bin/bash
# Copies this server's improvement records to other servers of the cluster, and checks that they arrived. The worker
# there then loads the layers from the shared pool and updates its own machines.
#
# Nothing does this by itself. Run it after every change, and at once after a withdrawal, also after one that `rollout`
# or `watch` made. Make all changes on one server, because its records replace those of the others. This script compares
# only the records. To see the machines of a server, run `kinship status` there.
#
# Usage:
#   share-records.sh USER@HOST...            (the user needs sudo rights there)
#   share-records.sh --check USER@HOST...    (only compares the records, and changes nothing)
#
# Exits with 1 if a server does not have the same records. The other servers still get them.

set -euo pipefail

RECORDS=/var/lib/virtax/worker/kinship/
# Withdrawals that are not in their record yet are noted in this server's memory, next to the records. Do not copy them.
SAME=(--delete --exclude withdrawn --exclude '*.new' --rsync-path "sudo rsync")

check=0
if [ "${1:-}" = --check ]; then
    check=1
    shift
fi
[ $# -gt 0 ] || { echo "usage: $0 [--check] USER@HOST..." >&2; exit 2; }
failed=0
for server in "$@"; do
    if [ $check -eq 0 ] && ! rsync -a "${SAME[@]}" "$RECORDS" "$server:$RECORDS"; then
        echo "FAILED: $server did not get all records. Its machines may still use a version that you withdrew" >&2
        failed=1
    elif ! different="$(rsync -rlcn --out-format='%o %n' "${SAME[@]}" "$RECORDS" "$server:$RECORDS")"; then
        echo "FAILED: the records of $server cannot be read" >&2
        failed=1
    elif [ -n "$different" ]; then
        printf 'FAILED: %s has other records:\n%s\n' "$server" "$different" >&2
        failed=1
    else
        echo "ok: $server has the same records"
    fi
done
exit $failed
