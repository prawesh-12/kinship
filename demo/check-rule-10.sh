#!/bin/bash
# Verify core rule 10: `vx::put` runs only on scouts (atlas.rs),
# and `vx::inside` is used only on scouts or read-only health checks.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
SRC_DIR="${SCRIPT_DIR}/../tool/src"

echo "=== vx::put call sites ==="
grep -rn 'vx::put' "$SRC_DIR" || true

echo "=== vx::inside call sites ==="
grep -rn 'vx::inside' "$SRC_DIR" || true
