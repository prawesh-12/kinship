#!/bin/bash
# Creates a parent machine, takes a snapshot point of it, and creates forks from that point.
# Writes the IDs (point, frozen disk, network, parent, forks) to ~/family.json or ~/family-WORK.json.
#
# Usage:
#   family.sh [fork_count] [work]    (default: 10 forks that run the checksum loop of parent.sh)
#     agent   the work of a coding agent: pip, git, archives, tests
#     data    turn web pages from .warc.gz files into clean text without duplicates
#     rl      the image of a coding task, from which rollouts are forked
#
# Optional env vars:
#   MEMORY  RAM per machine (default: 512M, or 768M for a named work)
#   AWAKE   Number of forks of a named work that stay awake (default: 2)
#   ON      The worker to create the machines on, in a cluster with several workers
#   NAME    A separate name for the family, so that two families can have the same work

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
FORK_COUNT="${1:-10}"
WORK="${2:-}"
NAME="${NAME:-$WORK}"
MEMORY="${MEMORY:-$([ -n "$WORK" ] && echo 768M || echo 512M)}"
OUTPUT_FILE="$HOME/family${NAME:+-$NAME}.json"

if [ -f "$OUTPUT_FILE" ]; then
    echo "This family already exists. To remove it, run family-remove.sh." >&2
    exit 1
fi

# Below this much free space on the worker, virtax creates no disks and reports no error.
free_gb="$(df --output=avail -BG / | tail -1 | tr -dc 0-9)"
if [ "$free_gb" -lt 22 ]; then
    echo "Only ${free_gb} GB are free, and virtax stops creating disks below 20 GB. Remove ~/virtax/target/virtax-try, or old build files of cargo." >&2
    exit 1
fi

# Reuse or create the "family" network.
net_id="$(vx network list --json | jq -r '[.. | objects | select(.name? == "family") | .id][0] // empty')"
if [ -z "$net_id" ]; then
    net_id="$(vx network create --name family --json | jq -r .id)"
fi

# Create the parent boot disk from Ubuntu 26.04.
boot_disk="$(vx disk from-image docker.io/library/ubuntu:26.04 --name "parent-boot-$$" --json | jq -r .id)"
vx disk wait "$boot_disk"

# Start the parent machine running parent.sh and wait until it reports progress.
if [ -n "$WORK" ]; then
    parent_script="$(cat "${SCRIPT_DIR}/work/begin.sh")"
else
    parent_script="$(cat "${SCRIPT_DIR}/parent.sh")"
fi
parent_id="$(vx machine create "$boot_disk" \
    --name "parent-$$" \
    ${ON:+--on "$ON"} \
    --cpus 1 \
    --memory "$MEMORY" \
    --net "eth0=${net_id}" \
    --wait \
    --json \
    -- bash -c "$parent_script" | jq -r .id)"

if [ -n "$WORK" ]; then
    vx machine exec "$parent_id" -- mkdir -p /work
    for file in common.py agent.sh "$WORK.sh" "$WORK.py"; do
        vx machine fs write "$parent_id" "/work/$file" < "${SCRIPT_DIR}/work/$file" > /dev/null
    done
    vx machine exec "$parent_id" -- sh -c "echo $WORK > /work/begin"
fi

until vx machine exec "$parent_id" -- cat /progress 2>/dev/null; do
    if vx machine exec "$parent_id" -- cat /work/failed 2>/dev/null; then
        vx machine exec "$parent_id" -- tail -20 /work/made.txt >&2
        vx machine stop "$parent_id" --force --wait || true
        vx machine remove "$parent_id" --disks all || true
        exit 1
    fi
    sleep 3
done
sleep 3

# Capture the shared point once libz.so.1 is pinned and the workload is running.
point_id="$(vx machine capture "$parent_id" --name "family-$$" --json | jq -r .id)"
vx point wait "$point_id"

frozen_disk="$(vx point get "$point_id" --json | jq -r '[.disks[] | select(.name == "boot") | .disk][0] // .disks[0].disk')"

# Spawn forks from copies of the frozen disk, all resuming from the same point.
forks=()
for i in $(seq "$FORK_COUNT"); do
    disk_copy="$(vx disk copy "$frozen_disk" --name "fork-$$-${i}" --json | jq -r .id)"
    vx disk wait "$disk_copy"

    fork_id="$(vx machine create "$disk_copy" \
        --point "$point_id" \
        --name "fork-$$-${i}" \
        ${ON:+--on "$ON"} \
        --net "eth0=${net_id}" \
        --wait \
        --json | jq -r .id)"
    forks+=("$fork_id")
done

vx machine stop "$parent_id" --wait || true

printf '%s\n' "${forks[@]}" | jq -R . | jq -s \
    --arg point "$point_id" \
    --arg frozen "$frozen_disk" \
    --arg net "$net_id" \
    --arg parent "$parent_id" \
    --arg begin "$([ "$WORK" = rl ] && echo 'python3 /work/rl.py rollout $n')" \
    '{point: $point, frozen: $frozen, net: $net, parent: $parent, forks: .} + (if $begin == "" then {} else {begin: $begin} end)' \
    > "$OUTPUT_FILE"

KINSHIP_FAMILY="$NAME" "${SCRIPT_DIR}/progress.sh"
if [ -n "$WORK" ] && [ "$FORK_COUNT" -gt "${AWAKE:-2}" ]; then
    echo "${AWAKE:-2} of them are awake, and the others sleep, because all together need more memory than a small server has."
    (KINSHIP_FAMILY="$NAME"; . "${SCRIPT_DIR}/lib.sh"; only "${AWAKE:-2}")
fi
