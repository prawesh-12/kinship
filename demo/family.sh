#!/bin/bash
# Create a parent machine, capture a snapshot point, and spawn forks from it.
# Writes metadata (point, frozen disk, network, parent, forks) to ~/family.json.
#
# Usage:
#   family.sh [fork_count]    (default: 20)
#
# Optional env vars:
#   MEMORY  RAM per machine (default: 512M)

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
FORK_COUNT="${1:-20}"
MEMORY="${MEMORY:-512M}"
OUTPUT_FILE="$HOME/family.json"

if [ -f "$OUTPUT_FILE" ]; then
    echo "There is a family already: family-remove.sh takes it away." >&2
    exit 1
fi

# virtax makes no disk, and says nothing, while the worker has less than this free.
free_gb="$(df --output=avail -BG / | tail -1 | tr -dc 0-9)"
if [ "$free_gb" -lt 22 ]; then
    echo "Only ${free_gb} GB are free, and virtax waits below 20. Remove ~/virtax/target/virtax-try, or old files of cargo." >&2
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
vx disk grow "$boot_disk" 4G || true
vx disk wait "$boot_disk"

# Start the parent machine running parent.sh and wait until it reports progress.
parent_script="$(cat "${SCRIPT_DIR}/parent.sh")"
parent_id="$(vx machine create "$boot_disk" \
    --name "parent-$$" \
    --cpus 1 \
    --memory "$MEMORY" \
    --net "eth0=${net_id}" \
    --wait \
    --json \
    -- bash -c "$parent_script" | jq -r .id)"

until vx machine exec "$parent_id" -- cat /progress 2>/dev/null; do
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
    '{point: $point, frozen: $frozen, net: $net, parent: $parent, forks: .}' \
    > "$OUTPUT_FILE"

"${SCRIPT_DIR}/progress.sh"
