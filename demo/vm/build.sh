#!/bin/bash
# Build virtax-worker, virtax-vmm, and virtax_host.ko (or specific packages) in the VM.
# Uses reduced LTO settings so the release build fits in the VM's memory.
#
# Usage:
#   build.sh [package ...]
#
# Optional env vars:
#   JOBS  Parallel cargo jobs (default: 4)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/../../.."

cd "$REPO_ROOT"

# shellcheck source=/dev/null
. ~/.cargo/env

export VIRTAX_BUILD=kinship
export CARGO_BUILD_JOBS="${JOBS:-4}"
export CARGO_PROFILE_RELEASE_LTO=off
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16

if [ $# -gt 0 ]; then
    exec cargo build --release "${@/#/-p=}"
fi

# cargo does not notice when the running kernel is different from the one the module was built for.
if [ -f target/release/virtax_host.ko ] && [[ "$(modinfo -F vermagic target/release/virtax_host.ko)" != "$(uname -r) "* ]]; then
    cargo clean --release -p virtax-host-module
fi
cargo build --release -p virtax-worker -p virtax-vmm

# The host module is compiled by virtax-host-module's build.rs for the running kernel.
module_path="$(find target/release/build -path '*/out/module/virtax_host.ko' -printf '%T@ %p\n' | sort -rn | head -n 1 | cut -d' ' -f2-)"
cp "$module_path" target/release/

ls -l target/release/virtax-worker target/release/virtax-vmm target/release/virtax_host.ko
