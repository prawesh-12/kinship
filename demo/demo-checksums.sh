#!/bin/bash
# The first demo, with a family that only compresses, decompresses, and checks data. Start with demo.sh instead.
# It has seven parts, needs the family of `family.sh 10`, and waits for Enter between the parts.
# The versions are recordings from this repository. With --model, a model writes new ones through brain.py.
#
# Usage:
#   demo-checksums.sh [--auto] [--model]    (--auto: do not wait, and fail if a part shows a wrong result)
#
# Optional env vars:
#   AWAKE  Number of forks that run (default: 5). The others sleep.

set -euo pipefail

# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

enough_room

AUTO=0 MODEL=0
for word in "$@"; do
    case "$word" in
        --auto) AUTO=1 ;;
        --model) MODEL=1 ;;
        *) fail "usage: demo-checksums.sh [--auto] [--model]" ;;
    esac
done
AWAKE="${AWAKE:-5}"
CARD="$FUNCTIONS/adler32_z/card.json"
work="$(mktemp -d)"
born=""
cleanup() {
    rm -rf "$work"
    [ -z "$born" ] || remove "$born"
}
trap cleanup EXIT

part() {
    echo
    echo "=== $1"
    [ $AUTO -eq 1 ] || read -r -p "(Enter) " _
}

show() {
    echo "\$ kinship ${*//$FUNCTIONS\//}" >&2
    "$K" "$@"
}

running=("${forks[@]:0:$AWAKE}")
sleeper="${forks[$AWAKE]:-}"

# Prints one line per running fork and the decompression speed of the whole family. Sets `family`.
table() {
    local id line
    family=0
    for id in "${running[@]}"; do
        line="$(timeout 20 vx machine exec "$id" -- cat /progress)"
        echo "$id  $line"
        [[ "$line" == *wrong=0 ]] || fail "$id has wrong results"
        family=$((family + $(sed 's/.*unpack=\([0-9]*\).*/\1/' <<< "$line")))
    done
    echo "the family decompresses $family MB/s"
}

for id in $("$K" status --json | jq -r '.[] | select(.share > 0) | .id'); do
    "$K" withdraw "$id" > /dev/null
done
only "$AWAKE"
sleep 5
declare -A before
for id in "${running[@]}"; do before[$id]="$(number "$id" total)"; done

part "1. The family at work: copies of one machine, all using the same code from the same memory"
table
slow=$family

part "2. Where does the whole family spend its time?"
show top --seconds 10 | head -9 | tee "$work/top"
grep -q 'adler32_z' "$work/top" || fail "top does not show adler32_z"

part "3. Faster versions, each compared with the original on live calls, in a stopped copy of a machine"
if [ $MODEL -eq 1 ]; then
    with="curl -sf --data-binary @- http://10.0.2.2:8902/" author="a model"
else
    echo "(recorded versions, judged live)"
    export KINSHIP_FAKE="$work/turn"
    with="KINSHIP_FAKE=$KINSHIP_FAKE sh $DEMO/../tool/tests/fake.sh" author="recorded"
fi
accepted="$(show propose "$CARD" --with "$with" --author "$author" --room 928 | tail -n 1)"
[ -n "$accepted" ] || fail "no version was accepted"
echo
echo "Here is one wrong version in detail:"
mkdir "$work/wrong-final"
"$K" gate "$CARD" "$FUNCTIONS/adler32_z/versions/wrong-final.c" -o "$work/wrong-final"
code=0
show judge "$CARD" "$work/wrong-final/new.bin" --calls 300 || code=$?
[ $code -eq 1 ] || fail "wrong-final was not refused (exit $code)"

part "4. Roll it out to one machine, then to all, while they work"
minutes=$((1 - AUTO))
id="$(show rollout "$CARD" "$accepted" --minutes $minutes --check "grep -q 'wrong=0\$' /progress" --json | jq -r .id)"
sleep 3
table
[ "$family" -gt $((slow * 5 / 4)) ] || fail "the family decompresses $family MB/s, compared to $slow MB/s before"
for one in "${running[@]}"; do
    expect "$id" "$one" has_it
    [ "$(number "$one" total)" -gt "${before[$one]}" ] || fail "$one lost its count"
done

part "5. A sleeping fork has it when it wakes up, and a new fork starts with it"
if [ -n "$sleeper" ]; then
    wake "$sleeper"
    expect "$id" "$sleeper" has_it
    echo "$sleeper woke up:  $(vx machine exec "$sleeper" -- cat /progress)"
    sleep_now "$sleeper"
fi
born="$(fork_of "$(jq -r .point "$FAMILY")" "$(jq -r .frozen "$FAMILY")" "demo-$$")"
expect "$id" "$born" has_it
sleep 3
echo "$born is new:   $(vx machine exec "$born" -- cat /progress)"
remove "$born"
born=""

part "6. One command takes it back, and one turns it on again"
show withdraw "$id" | head -1
for one in "${running[@]}"; do expect "$id" "$one" not_chosen; done
sleep 3
table
show share "$id" 100
for one in "${running[@]}"; do expect "$id" "$one" has_it; done

part "7. Kinship keeps judging it on new calls"
show watch "$id" --once --calls 300
show status "$id"

echo
echo "demo-checksums.sh: PASS"
