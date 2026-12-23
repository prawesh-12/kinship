#!/bin/bash
# End-to-end Kinship demo script.
# Runs all 7 parts, pausing for Enter between parts unless --auto is passed.
#
# Usage:
#   demo.sh [--auto]

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
K="${SCRIPT_DIR}/vm/k"
PROGRESS="${SCRIPT_DIR}/progress.sh"
CARD="${SCRIPT_DIR}/../functions/libz.so.1/adler32_z/card.json"
FAKE="${SCRIPT_DIR}/../tool/tests/fake.sh"
AUTO=0
[ "${1:-}" = "--auto" ] && AUTO=1

pause() {
    echo
    echo "--- $1 ---"
    if [ "$AUTO" -eq 0 ]; then
        read -r -p "Press Enter to continue..." _
    fi
}

show_family_table() {
    local output total_unpack=0
    output="$("$PROGRESS" || true)"
    echo "$output"
    total_unpack="$(awk '{
        for (i=1; i<=NF; i++) {
            if ($i ~ /^unpack=/) {
                split($i, a, "="); sum += a[2]
            }
        }
    } END { print sum+0 }' <<< "$output")"
    echo "FAMILY TOTAL unpack=${total_unpack} MB/s"
}

pause "1) Family at work (rates, wrong=0, total unpack MB/s)"
show_family_table

pause "2) Observe hot functions across the whole family (kinship top)"
"$K" top --seconds 10 --rate 100

pause "3) Propose with gate + live twin judge (fake proposer: refuse, refuse, refuse, accept)"
rm -f /tmp/kinship-fake
ACCEPTED_DIR="$("$K" propose "$CARD" --with "sh $FAKE" --tries 6 --calls 300 | tail -n 1)"
echo "Accepted try: ${ACCEPTED_DIR}"

pause "4) Gradual rollout (5% -> 25% -> 100%) with zero restarts"
"$K" rollout "$CARD" "$ACCEPTED_DIR" --steps 5,25,100 --minutes 1 --check "grep -q 'wrong=0$' /progress"
show_family_table

pause "5) Sleeping fork wakes with it; new fork from old point inherits it from birth"
fork1="$(jq -r '.forks[0]' ~/family.json)"
vx machine hibernate "$fork1" --wait
vx machine wake "$fork1" --wait
sleep 2
vx machine exec "$fork1" -- cat /progress

pause "6) Withdraw in one command and re-enable"
"$K" withdraw adler32_z-1
show_family_table
"$K" share adler32_z-1 100
show_family_table

pause "7) Status and watch summary"
"$K" status adler32_z-1

echo
echo "demo.sh: DONE"
