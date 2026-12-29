#!/bin/bash
# Remove the family that family.sh made: its machines, their disks, its point, and the improvements it had.
# The improvements' files are moved aside, to /var/lib/kinship/old/, not deleted. The tries stay. KINSHIP_FAMILY names
# the family. Another family's improvements are left alone.

set -uo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

# Its improvements: those over a layer of one of its machines. A layer's name begins with its machine's.
mapfile -t improvements < <(for id in "$(jq -r .parent "$FAMILY")" "${forks[@]}"; do
    sudo sh -c "grep -l '\"parent\": \"$id' /var/lib/virtax/worker/kinship/*.json 2>/dev/null"
done | xargs -rn1 basename -s .json | sort -u)
for id in "${improvements[@]}"; do "$K" withdraw "$id" > /dev/null 2>&1; done

for id in "${forks[@]}" "$(jq -r .parent "$FAMILY")"; do
    remove "$id"
done
"$K" scouts --remove > /dev/null
vx point remove "$(jq -r .point "$FAMILY")"

old="/var/lib/kinship/old/$(date +%Y%m%d-%H%M%S)"
sudo mkdir -p "$old/records" "$old/improvements"
for id in "${improvements[@]}"; do
    sudo mv "/var/lib/virtax/worker/kinship/$id.json" "$old/records/"
    if sudo test -d "/var/lib/kinship/improvements/$id"; then sudo mv "/var/lib/kinship/improvements/$id" "$old/improvements/"; fi
done
mv "$FAMILY" "$FAMILY.old"
echo "the family is gone, and its improvements are in $old"
