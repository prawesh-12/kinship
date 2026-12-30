#!/bin/bash
# Checks a safety rule in the source code: the tool only reads family machines. It writes files only into scouts
# (atlas.rs). The one program it runs inside a family machine is the health check, which has a time limit (health.rs).

set -euo pipefail

cd "$(dirname "$0")/../tool/src"
bad="$(grep -n 'vx::put(' ./*.rs | grep -v '^./atlas.rs:' || true)
$(grep -n 'inside_within(' ./*.rs | grep -v '^./health.rs:\|^./vx.rs:' || true)
$(grep -n 'vx::inside(' ./*.rs | grep -v 'scout.machine' | grep -v '^./atlas.rs:' || true)"
if [ -n "${bad//[[:space:]]/}" ]; then
    echo "these lines may write to a family machine, or run a program in it:" >&2
    echo "$bad" >&2
    exit 1
fi
echo "ok: the tool writes only to scouts, and only health checks run in family machines"
