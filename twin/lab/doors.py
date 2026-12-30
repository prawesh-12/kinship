#!/usr/bin/env python3
"""doors.py <elf>...: counts the functions that can have a door at their entry. They start with a 4-byte endbr64, and
have 5 unused padding bytes for the long jump in the same page, within reach of a 2-byte jump. Also prints the free
space after the last code byte."""
import re, subprocess, sys
for f in sys.argv[1:]:
    d = open(f, 'rb').read(); s = subprocess.run(['readelf', '-SW', f], capture_output=True, text=True).stdout
    m = re.search(r' \.text\s+PROGBITS\s+(\w+) (\w+) (\w+)', s); va, off, size = (int(x, 16) for x in m.groups()); t = d[off:off + size]
    e = [m.start() for m in re.finditer(b'\xf3\x0f\x1e\xfa', t) if m.start() % 16 == 0]  # function starts are 16-aligned
    pads = [(m.start(), m.end()) for m in re.finditer(rb'(?:\xcc{5,})|(?:(?:\x66)*\x2e?\x0f\x1f[\x40\x44\x80\x84][\x00]{1,5}|(?:\x66){1,}\x90)+', t)]
    pads = [(a, b) for a, b in pads if b % 16 == 0 and b - a >= 5]; import bisect; st = [a for a, _ in pads]; ok = 0
    for x in e:
        i = bisect.bisect_left(st, x - 126); hit = False
        while i < len(st) and st[i] <= x + 127 + 2:
            a, b = pads[i]; a = b - 5; hit |= -126 <= a - x - 2 <= 127 and (va + x) // 4096 == (va + a) // 4096 == (va + a + 4) // 4096; i += 1
        ok += hit
    seg = [l.split() for l in subprocess.run(['readelf', '-lW', f], capture_output=True, text=True).stdout.splitlines() if 'LOAD' in l and ' R E ' in l][0]
    end = int(seg[2], 16) + int(seg[5], 16); print(f'{f.split("/")[-1]:24} starts {len(e):6}  with a door {ok:6} ({100 * ok // max(1, len(e))}%)  free after code {-end % 4096} bytes')
