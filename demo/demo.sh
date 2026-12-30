#!/bin/bash
# The main demo in eight parts. It shows machines of coding agents, and speeds up the function that they use most. It
# needs `family.sh 5 agent`. If `family.sh 3 data` and `family.sh 1 rl` exist too, part 6 spreads the improvement to
# them. The demo waits for Enter between the parts.
# The versions are recordings from this repository. Claude wrote them, and one is wrong. With --model, a model writes
# new versions through brain.py.
#
# Usage:
#   demo.sh [--auto] [--model]    (--auto: do not wait, and fail if a part shows a wrong result)
#
# Optional env vars:
#   AWAKE  Number of agent machines that run (default: 2). The others sleep. Three fit into 8 GB only while they are
#   new.

set -euo pipefail

export KINSHIP_FAMILY=agent
# shellcheck source=lib.sh
. "$(cd "$(dirname "$0")" && pwd)/lib.sh"

AUTO=0 MODEL=0
for word in "$@"; do
    case "$word" in
        --auto) AUTO=1 ;;
        --model) MODEL=1 ;;
        *) fail "usage: demo.sh [--auto] [--model]" ;;
    esac
done
AWAKE="${AWAKE:-2}"
GIT="$DEMO/../functions/git/at_374dc0"
CARD="$GIT/card.json"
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
    echo "\$ kinship ${*//$DEMO\/..\//}" >&2
    "$K" "$@"
}

running=("${forks[@]:0:$AWAKE}")
sleeper="${forks[$AWAKE]:-}"
[ -n "$sleeper" ] || fail "at least one agent machine must be asleep. Create the family with more than $AWAKE forks"

table() {
    local id line
    for id in "${running[@]}"; do
        line="$(timeout 20 vx machine exec "$id" -- cat /progress)"
        echo "$id  $line"
        [[ "$line" == *wrong=0 ]] || fail "$id has wrong results"
    done
}

enough_room
echo "Preparing the families, which takes about a minute. No family has an improvement at the start. $AWAKE agent machines are awake, and all others sleep."
others=()
for name in data rl; do
    if [ -f "$HOME/family-$name.json" ]; then others+=("$name"); fi
done
# Every family starts without improvements. The other families sleep until they are needed.
for name in agent "${others[@]}"; do
    export KINSHIP_FAMILY=$name
    for id in $("$K" status --json | jq -r '.[] | select(.share > 0) | .id'); do "$K" withdraw "$id" > /dev/null; done
done
in_family() { (KINSHIP_FAMILY=$1; . "$DEMO/lib.sh"; shift; "$@"); }
for name in "${others[@]}"; do in_family "$name" only 0; done
export KINSHIP_FAMILY=agent
# After an hour, a machine's memory is full of cached files. A machine that wakes up loads only the pages that it uses.
only 0
# A server reports its free memory to virtax every ten seconds.
sleep 11
only "$AWAKE"
sleep 3
declare -A before
for id in "${running[@]}"; do before[$id]="$(number "$id" total)"; done

part "1. Machines of coding agents, all forked from one. Each installs packages, clones, unpacks, and tests, in its own order"
table

part "2. Where do all these machines spend their time?"
show top --seconds 15 | head -9 | tee "$work/top"
grep -q 'at_374dc0' "$work/top" || fail "top does not show at_374dc0, git's SHA-1"
echo "at_374dc0 is git's SHA-1. The file does not contain its name, so kinship uses its offset. The function also detects collision attacks."

part "3. Get a faster version. It must pass the function's own test, and then live calls in a stopped copy of a machine"
if [ $MODEL -eq 1 ]; then
    with="curl -sf --data-binary @- http://10.0.2.2:8902/" author="a model"
else
    echo "(Two recorded versions, judged live. The first one no longer detects the attacks.)"
    with="$DEMO/recorded.sh $work/turn $GIT/versions/wrong-blind.c $GIT/versions/ai.c" author="claude-opus-5-6, recorded"
fi
accepted="$(show propose "$CARD" --with "$with" --author "$author" --calls 200 | tail -n 1)"
[ -n "$accepted" ] || fail "no version was accepted"

part "4. Roll it out to one machine, then to all, while they work"
minutes=$((1 - AUTO))
id="$(show rollout "$CARD" "$accepted" --minutes $minutes --check "grep -q 'wrong=0\$' /progress" --json | jq -r .id)"
for one in "${running[@]}"; do
    expect "$id" "$one" has_it
    [ "$(number "$one" total)" -ge "${before[$one]}" ] || fail "$one lost its count"
done
table

part "5. A sleeping machine has it when it wakes up, and a new fork starts with it"
wake "$sleeper"
expect "$id" "$sleeper" has_it
echo "$sleeper woke up:  $(vx machine exec "$sleeper" -- cat /progress)"
sleep_now "$sleeper"
born="$(fork_of "$(jq -r .point "$FAMILY")" "$(jq -r .frozen "$FAMILY")" "demo-$$")"
expect "$id" "$born" has_it
echo "$born is new:  $(vx machine exec "$born" -- cat /progress)"
remove "$born"
born=""

part "6. Offer it to every other copy of git: Ubuntu has two, and other families have their own. Each is judged on its own live calls"
echo "(Only one agent machine stays awake during this part, because this small server has little memory.)"
sleep_now "${running[@]:1}"
for name in "${others[@]}"; do in_family "$name" only 1; done
code=0
show spread "$id" --minutes 0 --calls 100 || code=$?
[ $code -eq 0 ] || [ $code -eq 3 ] || fail "spread ended with $code"
if [ -f "$HOME/family-rl.json" ]; then
    KINSHIP_FAMILY=rl "$K" status --json | jq -e '[.[] | select(.share == 100)] | length > 0' > /dev/null || fail "the rl family did not get the improvement"
    echo
    echo "RL rollouts live for only a few seconds, and start with the improvement. This is the result of half a minute, all with the right reward:"
    KINSHIP_FAMILY=rl "$DEMO/rollouts.py" 30 3 | jq -r '"  \(.rollouts) rollouts. Creating a machine takes \(.made_s) s, and its task takes \(.task_s) s. Wrong rewards: \(.wrong)"'
fi
for name in "${others[@]}"; do in_family "$name" only 0; done
only "$AWAKE"

part "7. One command takes it back, and one turns it on again. The same tasks run with it, without it, and with it again"
mapfile -t both < <("$K" status --json | jq -r '.[] | select(.share > 0) | .id')
with="$(same_tasks "${running[0]}")"
for one in "${both[@]}"; do show withdraw "$one" | head -1; done
for one in "${running[@]}"; do expect "$id" "$one" not_chosen; done
without="$(same_tasks "${running[0]}")"
for one in "${both[@]}"; do show share "$one" 100; done
for one in "${running[@]}"; do expect "$id" "$one" has_it; done
again="$(same_tasks "${running[0]}")"
echo "Eight agent tasks take $with s of CPU time with it, $without s without it, and $again s with it again."
jq -en "($with + $again) / 2 < $without * 0.97" > /dev/null || fail "the tasks are not faster"
table

part "8. Kinship keeps judging it on new calls"
show watch "$id" --once --calls 200
show status "$id"

echo
echo "demo.sh: PASS"
