#!/bin/bash
# Workload run inside the parent virtax machine before taking the family snapshot.
# Pins libz.so.1 in memory so every fork shares the same physical code pages,
# then continuously benchmarks and verifies adler32, crc32, and zlib decompress.

set -euo pipefail

if [ ! -x /usr/bin/python3 ]; then
    apt-get update -q
    apt-get install -yq python3 zlib1g procps
fi

cat > /work.py <<'EOF'
import ctypes
import os
import random
import time
import zlib

LIBZ_PATH = "/usr/lib/x86_64-linux-gnu/libz.so.1"
PROT_READ = 1
MAP_SHARED = 1


def pin_library(path):
    """Map a file read-only and mlock its pages so the kernel does not evict them."""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.mmap.restype = ctypes.c_void_p

    fd = os.open(path, os.O_RDONLY)
    size = os.path.getsize(path)
    addr = libc.mmap(None, ctypes.c_size_t(size), PROT_READ, MAP_SHARED, fd, ctypes.c_long(0))
    if libc.mlock(ctypes.c_void_p(addr), ctypes.c_size_t(size)):
        raise OSError(ctypes.get_errno(), "mlock failed")


pin_library(LIBZ_PATH)

# Build 4000 deterministic inputs with a mix of boundary sizes and random lengths.
random.seed(1)
corpus = random.randbytes(1 << 20)
fixed_sizes = [0, 1, 15, 16, 17, 100, 1000, 5552, 5553, 16384, 70000, 200000]
inputs = []
for i in range(4000):
    length = fixed_sizes[i % 12] if i % 3 == 0 else int(10 ** random.uniform(0, 4.6))
    offset = random.randrange(len(corpus) - length)
    inputs.append(corpus[offset : offset + length])

expected_adler = [zlib.adler32(data) for data in inputs]
expected_crc = [zlib.crc32(data) for data in inputs]

page = (b"<li class=item>" + random.randbytes(40).hex().encode()) * 4000
packed = zlib.compress(page, 6)

wrong = 0
total = 0
cursor = 0


def measure_mb_per_sec(fn, duration=0.3):
    """Run fn repeatedly for duration seconds and return throughput in MB/s."""
    processed = 0
    start = time.perf_counter()
    while (elapsed := time.perf_counter() - start) < duration:
        processed += fn()
    return round(processed / elapsed / 1e6)


def make_checked_runner(fn, expected):
    def run():
        global wrong, cursor
        processed = 0
        for i in range(cursor, cursor + 100):
            idx = i % len(inputs)
            data = inputs[idx]
            if fn(data) != expected[idx]:
                wrong += 1
            processed += len(data)
        cursor += 100
        return processed

    return run


def run_decompress():
    global wrong
    if zlib.decompress(packed) != page:
        wrong += 1
    return len(page)


bench_adler = make_checked_runner(zlib.adler32, expected_adler)
bench_crc = make_checked_runner(zlib.crc32, expected_crc)

while True:
    adler_rate = measure_mb_per_sec(bench_adler)
    crc_rate = measure_mb_per_sec(bench_crc)
    unpack_rate = measure_mb_per_sec(run_decompress)
    total += 1

    with open("/progress.new", "w") as f:
        f.write(
            f"total={total} adler={adler_rate} crc={crc_rate} "
            f"unpack={unpack_rate} wrong={wrong}\n"
        )
    os.rename("/progress.new", "/progress")
EOF

# Prevent Linux memory compaction from relocating mlocked pages.
echo 0 > /proc/sys/vm/compact_unevictable_allowed

exec python3 /work.py
