#!/bin/bash
# Remove the family that family.sh made: its machines, their disks, its point, and the improvements it had.
# The improvements' files are moved aside, to /var/lib/kinship/old/, not deleted. The tries stay.

set -uo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

for id in "${forks[@]}" "$(jq -r .parent "$FAMILY")"; do
    remove "$id"
done
"$K" scouts --remove > /dev/null
vx point remove "$(jq -r .point "$FAMILY")"

old="/var/lib/kinship/old/$(date +%Y%m%d-%H%M%S)"
sudo mkdir -p "$old/records"
sudo find /var/lib/virtax/worker/kinship -name '*.json' -exec mv -t "$old/records" {} +
for part in improvements atlas watch.json; do
    if sudo test -e "/var/lib/kinship/$part"; then sudo mv "/var/lib/kinship/$part" "$old/"; fi
done
mv "$FAMILY" "$FAMILY.old"
echo "the family is gone, and its improvements are in $old"
