#!/bin/bash
# Stress test live insertion/withdrawal and hibernate/wake across all forks.
#
# Usage:
#   load.sh [minutes] [improvement_id]

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
K="${SCRIPT_DIR}/vm/k"
PROGRESS="${SCRIPT_DIR}/progress.sh"
MINUTES="${1:-10}"
ID="${2:-adler32_z-1}"

end_time=$((SECONDS + MINUTES * 60))
cycles=0
forks=($(jq -r '.forks[]' ~/family.json))
num_forks="${#forks[@]}"

echo "load.sh: running for ${MINUTES} min against ${ID} across ${num_forks} forks"

while [ "$SECONDS" -lt "$end_time" ]; do
    cycles=$((cycles + 1))
    echo "=== cycle ${cycles}: share 100 ==="
    "$K" share "$ID" 100
    "$K" status "$ID"

    # Every other cycle, hibernate and wake one fork while toggling.
    if [ $((cycles % 2)) -eq 0 ] && [ "$num_forks" -gt 0 ]; then
        idx=$((cycles % num_forks))
        target="${forks[$idx]}"
        echo "hibernate/wake ${target}"
        vx machine hibernate "$target" --wait
        vx machine wake "$target" --wait
    fi

    sleep 10

    echo "=== cycle ${cycles}: share 0 ==="
    "$K" share "$ID" 0
    "$K" status "$ID"
    sleep 10
done

echo "=== final progress check after ${cycles} cycles ==="
"$PROGRESS"
echo "load.sh: PASS (${cycles} cycles)"
