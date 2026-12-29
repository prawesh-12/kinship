#!/bin/bash
# Core rule 10: the tool only reads family machines. It writes files into scouts alone (atlas.rs), and runs programs
# in a family machine only for the health check, with a time limit (health.rs).

set -euo pipefail

cd "$(dirname "$0")/../tool/src"
bad="$(grep -n 'vx::put(' ./*.rs | grep -v '^./atlas.rs:' || true)
$(grep -n 'inside_within(' ./*.rs | grep -v '^./health.rs:\|^./vx.rs:' || true)
$(grep -n 'vx::inside(' ./*.rs | grep -v 'scout.machine' | grep -v '^./atlas.rs:' || true)"
if [ -n "${bad//[[:space:]]/}" ]; then
    echo "these may write to, or run in, a family machine:" >&2
    echo "$bad" >&2
    exit 1
fi
echo "ok: only scouts are written to, and only health checks run in family machines"
