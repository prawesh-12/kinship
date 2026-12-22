#!/bin/bash
# Verify in two throwaway forks that the guest Linux has everything Kinship needs.
# Prints one status line per check ("ok" or "NO") and cleans up both forks on exit.

set -uo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
FAMILY_FILE="$HOME/family.json"
LIBZ_PATH="/usr/lib/x86_64-linux-gnu/libz.so.1"

point_id="$(jq -r .point "$FAMILY_FILE")"
frozen_disk="$(jq -r .frozen "$FAMILY_FILE")"
net_id="$(jq -r .net "$FAMILY_FILE")"

# Build atlas.c from the repo path, falling back to ~/starter before phase 2.
atlas_src="${ATLAS:-${SCRIPT_DIR}/../tool/guest/atlas.c}"
if [ ! -f "$atlas_src" ]; then
    atlas_src="$HOME/starter/guest/atlas.c"
fi

if ! gcc -O2 -static -o /tmp/atlas "$atlas_src"; then
    echo "NO  atlas does not build (install build-essential)"
    exit 1
fi

failed=0
report() {
    local label="$1"
    local status="$2"
    local reason="${3:-}"
    if [ "$status" = "ok" ]; then
        echo "ok  ${label}"
    else
        echo "NO  ${label}: ${reason}"
        failed=1
    fi
}

create_throwaway_fork() {
    local suffix="$1"
    local disk_copy
    disk_copy="$(vx disk copy "$frozen_disk" --name "preflight-$$-${suffix}" --json | jq -r .id)"
    vx disk wait "$disk_copy" > /dev/null
    vx machine create "$disk_copy" \
        --point "$point_id" \
        --name "preflight-$$-${suffix}" \
        --net "eth0=${net_id}" \
        --egress eth0=none \
        --wait \
        --json | jq -r .id
}

run_in() {
    local machine_id="$1"
    shift
    timeout 60 vx machine exec "$machine_id" -- "$@"
}

fork_a="$(create_throwaway_fork a)"
fork_b="$(create_throwaway_fork b)"

cleanup() {
    for m in "$fork_a" "$fork_b"; do
        vx machine stop "$m" --wait > /dev/null 2>&1 || true
        vx machine remove "$m" --disks all > /dev/null 2>&1 || true
    done
}
trap cleanup EXIT

# 1. Guest kernel version
kernel="$(run_in "$fork_a" uname -r)"
if [[ "$kernel" == 6.18.* ]]; then
    report "kernel ${kernel}" ok
else
    report "kernel" no "${kernel}, expected 6.18.x"
fi

# 2. Root access for reading pagemap
if [ "$(run_in "$fork_a" id -u)" = "0" ]; then
    report "commands run as root" ok
else
    report "root" no "vx machine exec is not running as root"
fi

# 3. Compaction disabled for unevictable (mlocked) pages
if [ "$(run_in "$fork_a" cat /proc/sys/vm/compact_unevictable_allowed)" = "0" ]; then
    report "pinned pages are not moved" ok
else
    report "compaction" no "compact_unevictable_allowed is not 0"
fi

# 4. Copy atlas into both forks and compare libz.so.1 page mappings
for m in "$fork_a" "$fork_b"; do
    vx machine fs write "$m" /tmp/kinship-atlas < /tmp/atlas > /dev/null
    run_in "$m" chmod +x /tmp/kinship-atlas
done

pages_a="$(run_in "$fork_a" /tmp/kinship-atlas "$LIBZ_PATH")"
pages_b="$(run_in "$fork_b" /tmp/kinship-atlas "$LIBZ_PATH")"

if [ -n "$pages_a" ] && ! grep -q '^0 ' <<< "$pages_a"; then
    report "page numbers readable ($(wc -l <<< "$pages_a") pages of libz)" ok
else
    report "pagemap" no "could not read page frame numbers"
fi

if grep -q loose <<< "$pages_a"; then
    report "libz pinned" no "$(grep -c loose <<< "$pages_a") pages not pinned"
else
    report "all of libz pinned" ok
fi

if [ "$pages_a" = "$pages_b" ]; then
    report "two forks have libz at the same pages" ok
else
    report "same pages" no "page mappings differ across forks"
fi

# 5. Python process maps libz.so.1 and does not enforce IBT
work_pid="$(run_in "$fork_a" pgrep -f work.py | head -n 1)"
if run_in "$fork_a" grep -q libz.so.1 "/proc/${work_pid}/maps"; then
    report "python uses the shared libz.so.1" ok
else
    report "libz" no "work.py does not map libz.so.1"
fi

thread_features="$(run_in "$fork_a" grep x86_Thread_features "/proc/${work_pid}/status" || true)"
if [[ "$thread_features" != *ibt* ]]; then
    report "no IBT for programs (${thread_features:-no such line})" ok
else
    report "IBT" no "${thread_features}: indirect-branch tracking blocks the door"
fi

# 6. CPU features
cpu_flags="$(run_in "$fork_a" grep -m1 '^flags' /proc/cpuinfo)"
for flag in ssse3 pclmulqdq; do
    if [[ " ${cpu_flags} " == *" ${flag} "* ]]; then
        report "processor has ${flag}" ok
    else
        report "$flag" no "required by optimized implementations"
    fi
done

if [[ " ${cpu_flags} " == *" la57 "* ]]; then
    echo "note: la57 is present (page tables may use 5 levels)"
else
    echo "note: no la57 (4-level page tables)"
fi

# 7. Check that adler32_z starts with endbr64 and print the library build ID
vx machine fs read "$fork_a" "$LIBZ_PATH" > /tmp/libz.so.1
adler_offset="$(nm -D --defined-only /tmp/libz.so.1 | awk '$3 ~ /^adler32_z(@|$)/ { print $1; exit }')"
first_insn="$(objdump -d --start-address="0x${adler_offset}" --stop-address="$((0x${adler_offset} + 4))" /tmp/libz.so.1 | grep -m1 endbr64 || true)"

if [ -n "$first_insn" ]; then
    report "adler32_z at 0x${adler_offset} starts with endbr64" ok
else
    report "endbr64" no "adler32_z does not start with endbr64"
fi

echo "build id: $(readelf -n /tmp/libz.so.1 | awk '/Build ID/ { print $3 }')"
exit "$failed"
