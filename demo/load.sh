#!/bin/bash
# Applies and withdraws improvements over and over while every fork works, and regularly puts a fork to sleep and wakes
# it.
# Fails if a door is still open 10 s after its withdrawal, a change takes longer than 2 min, a result is wrong, a task
# count goes down, or a machine restarts.
#
# Usage:
#   load.sh [minutes] [improvement ...]    (default: 1 minute, and every improvement that a running machine has)

set -euo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

enough_room

MINUTES="${1:-1}"
shift || true
ids=("$@")
if [ ${#ids[@]} -eq 0 ]; then
    mapfile -t ids < <("$K" status --json | jq -r '.[] | select(.share > 0 and .counts.has_it > 0) | .id')
fi
[ ${#ids[@]} -gt 0 ] || fail "there is no active improvement. Run kinship rollout first"

mapfile -t awake < <(vx machine list --json | jq -r '.. | objects | select(.phase? == "running") | .id' | grep -xFf <(printf '%s\n' "${forks[@]}"))
[ ${#awake[@]} -gt 0 ] || fail "no fork is running"

boot() { timeout 20 vx machine exec "$1" -- cat /proc/sys/kernel/random/boot_id; }

declare -A boots totals share
for id in "${awake[@]}"; do
    boots[$id]="$(boot "$id")"
    totals[$id]="$(number "$id" total)"
done
for id in "${ids[@]}"; do share[$id]=100; done

said="$(mktemp)"
trap 'rm -f "$said"' EXIT
changes=0 sleeps=0 longest=0 slow=0
asleep="" slept_at=$SECONDS
until=$((SECONDS + MINUTES * 60))
echo "load.sh: $MINUTES min, ${#awake[@]} forks, ${ids[*]}"
while [ $SECONDS -lt $until ]; do
    id="${ids[RANDOM % ${#ids[@]}]}"
    share[$id]=$((100 - share[$id]))
    began=$(date +%s%N)
    "$K" share "$id" "${share[$id]}" > /dev/null 2> "$said" || fail "share $id ${share[$id]}: $(cat "$said")"
    cat "$said" >&2
    took=$((($(date +%s%N) - began) / 1000000))
    # The command also waits until the record is on disk, which can take long on a full laptop. The doors must close
    # without that wait.
    [ $took -le 120000 ] || fail "share $id ${share[$id]} took $took ms"
    open="$(sed -n 's/.*doors were closed after \([0-9]*\)\..*/\1/p' "$said")"
    [ "${open:-0}" -lt 10 ] || fail "a door of $id was open for $open s"
    longest=$((took > longest ? took : longest))
    slow=$((slow + (took > 1000)))
    changes=$((changes + 1))
    "$K" status --json | jq -e 'all(.[]; .adds_up and (.counts | .waiting + .going_out + .own_copy + .not_known == 0))' > /dev/null \
        || fail "after share $id ${share[$id]}: $("$K" status)"

    # Half of the changes happen while one fork is asleep.
    if [ -n "$asleep" ]; then
        wake "$asleep"
        sleeps=$((sleeps + 1))
        asleep=""
    # Do not do this more often. Each sleep keeps about 300 MB in the pool, and a full pool blocks every machine.
    elif [ $((SECONDS - slept_at)) -ge 30 ]; then
        asleep="${awake[RANDOM % ${#awake[@]}]}"
        sleep_now "$asleep"
        slept_at=$SECONDS
    fi
done
[ -z "$asleep" ] || wake "$asleep"
for id in "${ids[@]}"; do "$K" share "$id" 100 > /dev/null; done
sleep 3

for id in "${awake[@]}"; do
    right "$id"
    [ "$(boot "$id")" = "${boots[$id]}" ] || fail "$id restarted"
    [ "$(number "$id" total)" -gt "${totals[$id]}" ] || fail "$id: its total did not grow"
done
echo "load.sh: PASS. $changes changes of ${#awake[@]} machines, $sleeps sleeps, $slow changes over 1 s, the longest $longest ms, no wrong result, no restart"
