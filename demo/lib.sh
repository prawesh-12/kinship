# Shared functions of the demo scripts. Source this file inside the lab VM.

# shellcheck source=/dev/null
. ~/env

DEMO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
K="$DEMO/vm/k"
FUNCTIONS="$DEMO/../functions/libz.so.1"
# KINSHIP_FAMILY selects the family: agent, data, rl, or a name of your own. Empty means the checksum family.
export KINSHIP_FAMILY="${KINSHIP_FAMILY:-}"
FAMILY="$HOME/family${KINSHIP_FAMILY:+-$KINSHIP_FAMILY}.json"
mapfile -t forks < <(jq -r '.forks[]' "$FAMILY")

fail() {
    echo "FAILED: $*" >&2
    exit 1
}

# virtax reserves a quarter of its pool for new machines. When the rest is full, all writes of all machines block
# forever, without an error message. A demo writes less than 4 GiB.
enough_room() {
    local free
    free="$(vx cluster pool --json | jq '(([.volumes[] | .size - .used] | add) - .reserve) / 1073741824 | floor')"
    [ "$free" -ge 4 ] || fail "virtax's pool has ${free} GiB left for machines, but the demo needs 4 GiB. Remove a family that you do not use, with vx machine remove"
}

phase() { vx machine get "$1" --json | jq -r '[.. | .phase? // empty][0]'; }

# virtax refuses to wake a machine while it still counts the memory of another one that just went to sleep. So try
# again.
wake() {
    local id why _
    for id in "$@"; do
        why=""
        for _ in $(seq 12); do
            [ "$(phase "$id")" = running ] && continue 2
            why="$(vx machine wake "$id" --wait 2>&1)" && continue 2
            sleep 5
        done
        fail "$id does not wake up: $why"
    done
}

sleep_now() {
    local id
    for id in "$@"; do
        [ "$(phase "$id")" = hibernated ] || vx machine hibernate "$id" --wait > /dev/null 2>&1 || fail "$id does not hibernate"
    done
}

# only N: the first N forks run, and all others sleep.
only() {
    sleep_now "${forks[@]:$1}"
    wake "${forks[@]:0:$1}"
}

# number MACHINE KEY: the current value of total, adler, crc, unpack, or wrong, as reported by the machine's program.
number() {
    timeout 20 vx machine exec "$1" -- cat /progress | tr ' ' '\n' | sed -n "s/^$2=//p"
}

# rate MACHINE KEY: the median of five new readings.
rate() {
    local _
    for _ in 1 2 3 4 5; do
        number "$1" "$2"
        sleep 1
    done | sort -n | sed -n 3p
}

# same_tasks MACHINE: the CPU seconds for the same four agent tasks, run twice, while the machine's own work is paused.
# The machine is pinned to one processor for this. A laptop has fast and slow cores, and the tasks take twice as long on
# a slow one.
same_tasks() {
    local pid socket
    socket="$("$K" machines --json | jq -r --arg id "$1" '.[] | select(.id == $id) | .socket')"
    pid="$(pgrep -o -f "$socket")"
    sudo taskset -apc 0 "$pid" > /dev/null
    vx machine exec "$1" -- sh -c '
        touch /work/pause
        for i in $(seq 60); do [ /progress -nt /work/pause ] && break; sleep 1; done
        python3 /work/agent.py same 2
        rm -f /work/pause' | jq '[.[].processor_s] | add * 100 | round / 100'
    sudo taskset -apc "0-$(($(nproc) - 1))" "$pid" > /dev/null
}

# state ID MACHINE: the state of the improvement in the machine's memory.
state() {
    "$K" status "$1" --json | jq -r --arg id "$2" '.[0].machines[] | select(.id == $id) | .state'
}

# expect ID MACHINE STATE: waits up to 10 seconds for this state.
expect() {
    local found _
    for _ in $(seq 20); do
        found="$(state "$1" "$2")"
        [ "$found" = "$3" ] && return
        sleep 0.5
    done
    fail "the state of $1 in $2 is '$found', but it should be '$3'"
}

# layers_once ID MACHINE: checks that both layers are in the machine's chain exactly once, with the door above the code.
# Waits up to 5 seconds, because the worker updates its file a moment after the memory.
layers_once() {
    local chain _
    for _ in $(seq 10); do
        chain="$("$K" machines --json | jq -c --arg machine "$2" '.[] | select(.id == $machine) | .chain')"
        jq -e --arg code "kin-$1.code" --arg door "kin-$1.door" '
            [.[] | select(. == $door or startswith($door + "."))] as $doors
            | ([.[] | select(. == $code)] | length) == 1 and ($doors | length) == 1 and index($doors[0]) > index($code)' <<< "$chain" > /dev/null && return
        sleep 0.5
    done
    fail "$2 must have both layers of $1 exactly once, with the door above the code. Its layers: $chain"
}

right() {
    local id wrong
    for id in "$@"; do
        wrong="$(number "$id" wrong)"
        [ "$wrong" = 0 ] || fail "$id counted ${wrong:-no answer} wrong results"
    done
}

# fork_of POINT DISK NAME: creates a machine from a point and prints its ID.
fork_of() {
    local copy
    copy="$(vx disk copy "$2" --name "$3" --json | jq -r .id)"
    vx disk wait "$copy" > /dev/null 2>&1
    vx machine create "$copy" --point "$1" --name "$3" --net "eth0=$(jq -r .net "$FAMILY")" --wait --json 2> /dev/null | jq -r .id
}

frozen_disk() {
    vx point get "$1" --json | jq -r '([.disks[] | select(.name == "boot")][0] // .disks[0]).disk'
}

remove() {
    vx machine stop "$1" --force --wait > /dev/null 2>&1
    vx machine remove "$1" --disks all > /dev/null 2>&1
}
