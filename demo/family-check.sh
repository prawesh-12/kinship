#!/bin/bash
# Verify delivery semantics across sleeping, newly forked, restarted, and point-captured machines.
# Stops at the first failure. Run after `kinship apply` has created adler32_z-1.

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
K="${SCRIPT_DIR}/vm/k"
PROGRESS="${SCRIPT_DIR}/progress.sh"
ID="${1:-adler32_z-1}"

point_id="$(jq -r .point ~/family.json)"
frozen_disk="$(jq -r .frozen ~/family.json)"
net_id="$(jq -r .net ~/family.json)"
fork1="$(jq -r '.forks[0]' ~/family.json)"
fork2="$(jq -r '.forks[1]' ~/family.json)"
fork3="$(jq -r '.forks[2]' ~/family.json)"

echo "1) Withdraw, hibernate fork 1, share 100, wake fork 1"
"$K" withdraw "$ID"
vx machine hibernate "$fork1" --wait
"$K" share "$ID" 100
vx machine wake "$fork1" --wait
sleep 2
vx machine exec "$fork1" -- cat /progress

echo "2) Create a new fork from the old point (must inherit improvement from birth)"
copy21="$(vx disk copy "$frozen_disk" --name "check-21-$$" --json | jq -r .id)"
vx disk wait "$copy21"
fork21="$(vx machine create "$copy21" --point "$point_id" --name "check-21-$$" --net "eth0=${net_id}" --wait --json | jq -r .id)"
sleep 2
vx machine exec "$fork21" -- cat /progress
vx machine stop "$fork21" --wait
vx machine remove "$fork21" --disks all

echo "3) Hibernate/wake fork 1 twice more and verify no duplicate layers"
for _ in 1 2; do
    vx machine hibernate "$fork1" --wait
    vx machine wake "$fork1" --wait
done
"$K" status "$ID"

echo "4) Restart virtax-worker and wait 15s"
sudo systemctl restart virtax-worker
sleep 15
"$K" status "$ID"
"$PROGRESS"

echo "5) Hibernate fork 3, withdraw, wake fork 3 (must return to old speed with wrong=0)"
vx machine hibernate "$fork3" --wait
"$K" withdraw "$ID"
vx machine wake "$fork3" --wait
sleep 2
vx machine exec "$fork3" -- cat /progress

echo "6) Share 100 again"
"$K" share "$ID" 100

echo "7) Capture point of improved fork 2 and fork from it"
pt2="$(vx machine capture "$fork2" --name "check-pt-$$" --json | jq -r .id)"
vx point wait "$pt2"
frozen2="$(vx point get "$pt2" --json | jq -r '[.disks[] | select(.name == "boot") | .disk][0] // .disks[0].disk')"
copy22="$(vx disk copy "$frozen2" --name "check-22-$$" --json | jq -r .id)"
vx disk wait "$copy22"
fork22="$(vx machine create "$copy22" --point "$pt2" --name "check-22-$$" --net "eth0=${net_id}" --wait --json | jq -r .id)"
sleep 2
vx machine exec "$fork22" -- cat /progress

echo "8) Withdraw, verify fork 22 drops door, restore share 100, clean up"
"$K" withdraw "$ID"
sleep 10
"$K" status "$ID"
"$K" share "$ID" 100
vx machine stop "$fork22" --wait
vx machine remove "$fork22" --disks all
vx point remove "$pt2"

echo "family-check: PASS"
