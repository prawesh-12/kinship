#!/usr/bin/env python3
"""lab.py <workdir> [calls]: stops a live Linux guest at real calls of pack(), runs every candidate in a twin, and
prints the verdicts. Runs as a normal user. The workdir contains vmlinux and the output of build.sh."""
import json, os, re, socket, struct, subprocess, sys, time
W, N, MB = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 60, 128
os.chdir(W); RAM = 'run/ram'; open(RAM, 'wb').truncate(MB << 20)
def con(p):
    for _ in range(400):
        try: k = socket.socket(socket.AF_UNIX); k.settimeout(20); k.connect(p); return k
        except OSError: time.sleep(.01)
    raise RuntimeError(p)
for x in 'sqg':
    if os.path.exists('run/' + x): os.unlink('run/' + x)
vm = subprocess.Popen(['qemu-system-x86_64', '-machine', 'pc,accel=kvm,memory-backend=m', '-cpu', 'host', '-smp', '2', '-m', str(MB), '-nodefaults', '-display', 'none',
    '-object', f'memory-backend-file,id=m,size={MB}M,mem-path={RAM},share=on', '-kernel', 'vmlinux', '-initrd', 'initrd.gz', '-append', 'quiet loglevel=0 panic=1 norandmaps',
    '-serial', 'unix:run/s,server=on,wait=off', '-qmp', 'unix:run/q,server=on,wait=off', '-chardev', 'socket,id=g,path=run/g,server=on,wait=off', '-gdb', 'chardev:g'], stderr=open('run/err', 'w'))
def main():
    s = con('run/s').makefile('r'); q = con('run/q').makefile('rw'); q.readline()
    def qmp(c, **a):
        q.write(json.dumps({'execute': c, 'arguments': a}) + '\n'); q.flush()
        while True:
            r = json.loads(q.readline())
            if 'return' in r: return r['return']
            if 'error' in r: raise RuntimeError(r)
    qmp('qmp_capabilities'); entry = int(s.readline().split()[1], 16); g = con('run/g'); buf = b''
    def recv():
        nonlocal buf
        while True:
            m = re.search(rb'\$([^#]*)#..', buf)
            if m: buf = buf[m.end():]; g.sendall(b'+'); return m[1].decode()
            buf += g.recv(65536)
    def cmd(c, wait=True): g.sendall(f'${c}#{sum(c.encode()) & 255:02x}'.encode()); return recv() if wait else None
    cmd('?'); cmd(f'Z1,{entry:x},1'); cmd('vCont;c', False); out = []; t0 = time.time()
    for i in range(-2, N):  # the first two calls only warm up: the guest has not mapped the code page yet
        stop = recv(); tid = re.search(r'thread:([^;]+)', stop)[1]; cmd('Hg' + tid); f = bytes.fromhex(cmd('g').replace('x', '0'))
        gpr = struct.unpack_from('<17Q', f); kgs = struct.unpack_from('<Q', f, 136 + 4 + 24 + 16)[0]
        assert gpr[16] == entry, hex(gpr[16])
        text = qmp('human-monitor-command', **{'command-line': 'info registers -a'}); mine = next(c for c in text.split('CPU#')[1:] if int(re.search(r'RIP=(\w+)', c)[1], 16) == entry)
        def seg(n):
            m = re.search(rf'^{n}\s*=(\w+) (\w+) (\w+) (\w+)', mine, re.M); sel, base, lim, fl = (int(x, 16) for x in m.groups()); b = lambda k, w=1: fl >> k & (1 << w) - 1
            return struct.pack('<QIH8BxB', base, lim, sel, b(8, 4), b(15), b(13, 2), b(22), b(12), b(21), b(23), b(20), 0)
        def seg_(n): r = bytearray(seg(n)); r[22] = 0 if r[15] else 1; r[23] = 0; return bytes(r)
        def dt(n): m = re.search(rf'^{n}=\s*(\w+) (\w+)', mine, re.M); return struct.pack('<QH6x', int(m[1], 16), int(m[2], 16))
        cr = {k: int(re.search(rf'{k}=(\w+)', mine)[1], 16) for k in ('CR0', 'CR2', 'CR3', 'CR4', 'EFER', 'RFL')}
        # gdb order: ax bx cx dx si di bp sp; kvm order: ax bx cx dx si di sp bp
        r = list(gpr[:6]) + [gpr[7], gpr[6]] + list(gpr[8:16]) + [gpr[16], cr['RFL']]
        regs = struct.pack('<18Q', *r)
        sregs = b''.join(seg_(n) for n in ('CS', 'DS', 'ES', 'FS', 'GS', 'SS', 'TR', 'LDT')) + dt('GDT') + dt('IDT') + struct.pack('<7Q', cr['CR0'], cr['CR2'], cr['CR3'], cr['CR4'], 0, cr['EFER'], 0xfee00900) + bytes(32)
        x = b''.join(struct.pack('<QQ', int(m[1][16:], 16), int(m[1][:16], 16)) for m in (re.match(r'(.*)', re.sub(r'\s', '', k)[-32:]) for k in re.findall(r'[XYZ]MM\d\d=([0-9a-f ]+)', mine)[:16])); assert len(x) == 256
        fpu = bytes(128) + struct.pack('<HHBxHQQ', 0x37f, 0, 0, 0, 0, 0) + x + struct.pack('<II', 0x1f80, 0)
        open('run/state', 'wb').write(regs + sregs + fpu + struct.pack('<Q', kgs))
        ret = struct.unpack('<Q', bytes.fromhex(cmd(f'm{gpr[7]:x},8')))[0]; n = gpr[3]  # third argument is rdx
        p = subprocess.run(['./twin', RAM, 'run/state', hex(ret)] + ['-'] + sorted(f for f in os.listdir('.') if f.endswith('.bin')), capture_output=True, text=True)
        if p.returncode: raise RuntimeError(p.stderr)
        j = json.loads(p.stdout)
        if i >= 0: out += [dict(v, call=i, n=n, old_us=j['old_us'], old_cold_us=j['old_cold_us']) for v in j['runs']]
        cmd(f'z1,{entry:x},1'); cmd(f'vCont;s:{tid}'); cmd(f'Z1,{entry:x},1'); cmd('vCont;c', False)
    R = {'live_calls': N, 'seconds': round(time.time() - t0, 1), 'candidates': {}}
    for name in dict.fromkeys(v['name'] for v in out):
        a = [v for v in out if v['name'] == name]; ok = [v for v in a if v['finished']]; bad = [v for v in ok if v['registers_differ'] or v['live_bytes_differ']]; med = lambda k: sorted(v[k] for v in ok)[len(ok) // 2] if ok else None
        R['candidates'][name] = {'finished': f'{len(ok)}/{len(a)}', 'calls_that_differ': len(bad), 'first_difference_at_call': bad[0]['call'] if bad else None, 'sizes_that_differ': sorted({v['n'] for v in bad})[:4], 'only_in_memory_not_in_registers': sum(not v['registers_differ'] for v in bad),
            'dead_stack_bytes_max': max((v['dead_stack_bytes'] for v in ok), default=None), 'physical_pages_differ_max': max((v['physical_pages_differ'] for v in ok), default=None), 'old_us_total': round(sum(v['old_us'] for v in ok)), 'new_us_total': round(sum(v['new_us'] for v in ok)), 'cold_us_total': [round(sum(v[k] for v in ok)) for k in ('old_cold_us', 'cold_us')], 'setup_us_median': med('setup_us'), 'compare_us_median': med('compare_us')}
    json.dump(out, open('run/all.json', 'w')); return R
try: r = main(); print(json.dumps(r, indent=1)); json.dump(r, open('run/results.json', 'w'), indent=1)
finally: vm.kill()
