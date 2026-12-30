#!/bin/bash
# Answers the tasks of `kinship propose` with recorded versions, one after another: recorded.sh COUNTER FILE...
set -euo pipefail
cat > /dev/null
turn="$(cat "$1" 2> /dev/null || echo 1)"
echo $((turn + 1)) > "$1"
shift
cat "${@:$((turn < $# ? turn : $#)):1}"
