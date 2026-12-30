#!/bin/bash
# Prints the latest /progress line of every fork of the family named by KINSHIP_FAMILY (~/family.json by default).
# Exits with 1 if a fork does not respond or reports wrong results.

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
