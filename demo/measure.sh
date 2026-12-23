#!/bin/bash
# Collect Kinship benchmark and verification measurements into OUT/results.json and OUT/table.md.
#
# Usage:
#   measure.sh [OUT_DIR] [part]
#
# Parts: speed, delivery, observer, survey, all (default: all)

set -euo pipefail

# shellcheck source=/dev/null
. ~/env

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
K="${SCRIPT_DIR}/vm/k"
OUT_DIR="${1:-${SCRIPT_DIR}/results}"
PART="${2:-all}"

mkdir -p "$OUT_DIR"

HOST_CPU="$(lscpu | awk -F: '/Model name/ { gsub(/^ +/, "", $2); print $2; exit }')"
HOST_KERNEL="$(uname -r)"
FORK_COUNT="$(jq '.forks | length' ~/family.json)"
COMMIT="$(git -C "${SCRIPT_DIR}/.." rev-parse --short HEAD 2>/dev/null || echo unknown)"

measure_speed() {
    local label="$1"
    local out_file="${OUT_DIR}/speed-${label}.txt"
    : > "$out_file"
    for _ in $(seq 10); do
        "${SCRIPT_DIR}/progress.sh" >> "$out_file" || true
        sleep 1
    done
    echo "saved ${out_file}"
}

measure_delivery() {
    local id="${1:-adler32_z-1}"
    local start_ns end_ns elapsed_ms
    "$K" share "$id" 0 > /dev/null
    start_ns="$(date +%s%N)"
    "$K" share "$id" 100 > /dev/null
    end_ns="$(date +%s%N)"
    elapsed_ms=$(( (end_ns - start_ns) / 1000000 ))
    echo "delivery_ms=${elapsed_ms}" > "${OUT_DIR}/delivery.txt"
    echo "delivery ${id}: ${elapsed_ms} ms"
}

measure_observer() {
    "$K" top --seconds 10 --rate 100 --json > "${OUT_DIR}/top.json"
    echo "saved ${OUT_DIR}/top.json"
}

measure_survey() {
    "$K" survey --json \
        /usr/lib/x86_64-linux-gnu/libz.so.1 \
        /usr/lib/x86_64-linux-gnu/libc.so.6 \
        /usr/lib/x86_64-linux-gnu/libcrypto.so.3 \
        /usr/lib/x86_64-linux-gnu/libzstd.so.1 \
        /usr/lib/x86_64-linux-gnu/liblzma.so.5 \
        > "${OUT_DIR}/survey.json" 2>/dev/null || true
    echo "saved ${OUT_DIR}/survey.json"
}

case "$PART" in
    speed)    measure_speed "${3:-snapshot}" ;;
    delivery) measure_delivery "${3:-adler32_z-1}" ;;
    observer) measure_observer ;;
    survey)   measure_survey ;;
    all)
        measure_speed after
        measure_delivery adler32_z-1
        measure_observer
        measure_survey
        ;;
    *)
        echo "Unknown part: $PART" >&2
        exit 2
        ;;
esac

cat > "${OUT_DIR}/table.md" <<EOF
# Kinship Measurements

- CPU: ${HOST_CPU}
- Kernel: ${HOST_KERNEL}
- Forks: ${FORK_COUNT}
- Commit: ${COMMIT}
- Environment: lab VM running inside laptop

Generated files in \`${OUT_DIR}\`. Run \`plot.py\` to render SVG charts.
EOF

echo "wrote ${OUT_DIR}/table.md"
