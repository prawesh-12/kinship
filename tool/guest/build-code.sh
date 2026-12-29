#!/bin/bash
# Build function `kinship_new` and its read-only constants into one flat binary block.

set -euo pipefail

if [ $# -ne 2 ]; then
    echo "Usage: $0 <new.c> <out.bin>" >&2
    exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
obj="${2%.bin}.o"

gcc -O2 -fPIC -ffreestanding -fcf-protection=none -fno-stack-protector \
    -fno-asynchronous-unwind-tables -fno-jump-tables -fno-plt \
    -ffunction-sections -mno-red-zone -malign-data=abi -Wall \
    -include "${SCRIPT_DIR}/hidden.h" -c "$1" -o "$obj"

ld -T "${SCRIPT_DIR}/flat.ld" -e kinship_new -o "${obj}.elf" "$obj"
objcopy -O binary "${obj}.elf" "$2"
stat -c '%s bytes in %n' "$2"
