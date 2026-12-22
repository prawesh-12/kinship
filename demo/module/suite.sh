#!/bin/bash
# suite.sh <virtax checkout> [test name filter]: the module's memory suite in its own throwaway VM. Nothing is loaded on this computer.
set -euo pipefail
lab=$(cd "$(dirname "$0")" && pwd)
export VIRTAX_TRY_FILTER=${2:-}
command -v zig > /dev/null || { echo "zig 0.17.1 must be on PATH (virtax/setup installs it)" >&2; exit 1; }
repo=$(cd "$1" && pwd)
release=$("$lab/prepare-kernel.sh" "$repo")
exec "$repo/worker/kernel/try/in-vm" "$repo/target/virtax-try/stock/$release"
