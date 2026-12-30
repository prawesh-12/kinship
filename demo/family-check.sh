#!/bin/bash
# Tests every way a machine can get or lose an improvement: while running, while asleep, as a new fork, after a worker
# restart, and through a new point. Stops at the first error. Leaves the improvement at share 100.
#
# Usage:
#   family-check.sh [improvement]    (default: adler32_z-1)
#   KINSHIP_FAMILY=agent family-check.sh at_374dc0-1

set -euo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

ID="${1:-adler32_z-1}"
# The checksum family reports the speed of each function. The other families count tasks, so for them only the contents
# of memory are checked.
case "$ID" in crc32_z-*) KEY=crc ;; *) KEY=adler ;; esac
[ -z "$KINSHIP_FAMILY" ] || KEY=""
one="${forks[0]}" two="${forks[1]}" three="${forks[2]}"
point="$(jq -r .point "$FAMILY")"
made=() points=()

cleanup() {
    local id
    for id in "${made[@]}"; do remove "$id"; done
    for id in "${points[@]}"; do vx point remove "$id" > /dev/null 2>&1; done
}
trap cleanup EXIT

# Prints the current speed of the function in this machine. For a family that does not measure it, waits a little and
# prints nothing.
now_at() { if [ -n "$KEY" ]; then rate "$1" "$KEY"; else sleep 8; fi; }
said() { [ -z "$1" ] || echo ": $KEY at $1 MB/s"; }

only 3
"$K" withdraw "$ID" > /dev/null
slow="$(now_at "$one")"
echo "ok  withdrawn$(said "$slow")"

# new MACHINE WHY: checks that the machine has the improvement and is faster.
new() {
    local now
    expect "$ID" "$1" has_it
    layers_once "$ID" "$1"
    now="$(now_at "$1")"
    [ -z "$KEY" ] || [ "$now" -gt $((slow * 3 / 2)) ] || fail "$2: $KEY at $now MB/s, not faster than $slow"
    right "$1"
    echo "ok  $2$(said "$now")"
}

old() {
    local now
    expect "$ID" "$1" not_chosen
    now="$(now_at "$1")"
    [ -z "$KEY" ] || [ "$now" -lt $((slow * 3 / 2)) ] || fail "$2: $KEY at $now MB/s, still faster than $slow"
    right "$1"
    echo "ok  $2$(said "$now")"
}

before="$(number "$one" total)"
sleep_now "$one"
"$K" share "$ID" 100 > /dev/null
new "$two" "given to a running fork"
wake "$one"
new "$one" "given while the fork slept"
# The next task can take a few seconds. If the machine had restarted, the count would be small again.
for _ in $(seq 30); do
    # A machine may not respond right after it wakes.
    after="$(number "$one" total)" || after=0
    [ "$after" -gt "$before" ] && break
    sleep 1
done
[ "$after" -gt "$before" ] || fail "$one has a count of $after now, but it had $before before it went to sleep"

fork="$(fork_of "$point" "$(jq -r .frozen "$FAMILY")" "check-old-$$")"
made+=("$fork")
new "$fork" "a new fork of the old point has it from birth"
remove "$fork"
made=()

for _ in 1 2; do
    sleep_now "$one"
    wake "$one"
done
new "$one" "asleep and awake twice more"

sudo systemctl restart virtax-worker
until vx node list > /dev/null 2>&1; do sleep 1; done
sleep 5
new "$one" "the worker started again"

now_point="$(vx machine capture "$two" --name "check-point-$$" --json | jq -r .id)"
points+=("$now_point")
vx point wait "$now_point" > /dev/null 2>&1
fork="$(fork_of "$now_point" "$(frozen_disk "$now_point")" "check-new-$$")"
made+=("$fork")
new "$fork" "a fork of an improved fork"

sleep_now "$three"
"$K" withdraw "$ID" > /dev/null
old "$fork" "taken from the fork of an improved fork"
old "$one" "taken from a running fork"
wake "$three"
old "$three" "taken while the fork slept"

"$K" share "$ID" 100 > /dev/null
new "$one" "given again"
echo "family-check: PASS"
