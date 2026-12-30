#!/bin/bash
# Removes a family made by family.sh: its machines, their disks, its point, and its improvements. The improvements'
# files are moved to /var/lib/kinship/old/ and not deleted. The tries stay in place. KINSHIP_FAMILY selects the family.
# The improvements of other families are not touched.

set -uo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

# This family's improvements are those on a layer of one of its machines. A layer's name starts with the machine's ID.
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
echo "the family is removed. Its improvements are now in $old"
