#!/bin/bash
# Print the latest /progress line from every fork of the family that KINSHIP_FAMILY names (~/family.json when none).
# Exits with 1 if any fork fails to respond or reports wrong != 0.

# shellcheck source=/dev/null
. ~/env

failed=0

for machine_id in $(jq -r '.forks[]' ~/family"${KINSHIP_FAMILY:+-$KINSHIP_FAMILY}".json); do
    if ! line="$(timeout 20 vx machine exec "$machine_id" -- cat /progress 2>&1)"; then
        line="does not answer: ${line}"
    fi

    echo "${machine_id} ${line}"
    if [[ "$line" != *"wrong=0" ]]; then
        failed=1
    fi
done

exit "$failed"
