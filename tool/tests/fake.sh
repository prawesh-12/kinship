#!/bin/bash
# Deterministic fake proposer for testing the propose/gate/judge loop without an LLM.
# Yields: 1) wrong-late.c, 2) calls-memcpy.c, 3) wrong-final.c, 4+) good.c.

set -euo pipefail

# Read and discard task text from stdin.
cat > /dev/null

COUNTER_FILE="${KINSHIP_FAKE:-/tmp/kinship-fake}"
HOME_DIR="${KINSHIP_HOME:-$(cd "$(dirname "$0")/../.." && pwd)}"

count=0
if [ -f "$COUNTER_FILE" ]; then
    count="$(cat "$COUNTER_FILE")"
fi
count=$((count + 1))
echo "$count" > "$COUNTER_FILE"

case "$count" in
    1) cat "${HOME_DIR}/functions/libz.so.1/adler32_z/versions/wrong-late.c" ;;
    2) cat "${HOME_DIR}/tool/tests/gate/calls-memcpy.c" ;;
    3) cat "${HOME_DIR}/functions/libz.so.1/adler32_z/versions/wrong-final.c" ;;
    *) cat "${HOME_DIR}/functions/libz.so.1/adler32_z/versions/good.c" ;;
esac
