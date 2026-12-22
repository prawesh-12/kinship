#!/bin/bash
# build.sh <workdir> [real]: guest files, candidates and the twin runner
set -e; S=$(cd "$(dirname "$0")"; pwd); W=$1; mkdir -p $W/root/{proc,dev,lib,lib64,tmp} $W/run; cd $W
gcc -O1 -fPIC -shared -fcf-protection=none -DOLD -Wl,-z,separate-code,-soname,libpack.so -o root/lib/libpack.so "$S/pack.c"
for c in SAME GOOD BAD_TAIL BAD_LENGTH BAD_EMPTY; do gcc -O1 -fPIC -ffreestanding -fcf-protection=none -D$c -c -o $c.o "$S/pack.c"
  [ -z "$(readelf -r $c.o | grep 'rela.text')" ] || { echo "$c needs data outside its code"; exit 1; }; objcopy -O binary -j .text $c.o $c.bin; done
if [ "$2" = real ]; then cp -L /lib/x86_64-linux-gnu/libz.so.1 root/lib/; gcc -O1 -w -DREAL -o root/svc "$S/svc.c" root/lib/libz.so.1 -Wl,-rpath,/lib; rm -f *.bin
  for c in GOOD BAD_LATE BAD_FINAL; do gcc -O2 -fPIC -ffreestanding -fcf-protection=none -D$c -c -o $c.o "$S/adler.c"; [ -z "$(readelf -r $c.o | grep 'rela.text')" ] || { echo "$c needs data"; exit 1; }; objcopy -O binary -j .text $c.o $c.bin; done
else gcc -O1 -w -o root/svc "$S/svc.c" root/lib/libpack.so -Wl,-rpath,/lib; fi
gcc -O1 -static -o root/init "$S/init.c"; gcc -O2 -Wall -Wno-misleading-indentation -o twin "$S/twin.c"
cp -L /lib/x86_64-linux-gnu/libc.so.6 root/lib/; cp -L /lib64/ld-linux-x86-64.so.2 root/lib64/
(cd root; find . | cpio -o -H newc --quiet | gzip -1) > initrd.gz; stat -c '%s %n' *.bin
