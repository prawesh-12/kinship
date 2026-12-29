/* fuzz NEW.c's kinship_new against the libz of this computer: sizes, alignments, and starting values that no live call
   may have. The buffer lies against a page that cannot be read, at its end or at its beginning.
     gcc -O2 -DNAME=crc32_z -o fuzz fuzz.c NEW.c -lz && ./fuzz [seconds] */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <zlib.h>

unsigned long kinship_new(unsigned long start, const unsigned char *buf, unsigned long len);

static unsigned long long seed = 88172645463325252ull;
static unsigned long long next(void) {
  seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
  return seed;
}

int main(int count, char **word) {
  const size_t room = 1 << 20;
  unsigned char *all = mmap(0, room + 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0), *in = all + 4096;
  if (all == MAP_FAILED || mprotect(all, 4096, PROT_NONE) || mprotect(in + room, 4096, PROT_NONE)) return 2;
  time_t until = time(0) + (count > 1 ? atoi(word[1]) : 20);
  unsigned long calls = 0;
  for (; calls % 256 || time(0) < until; calls++) {
    if (calls % 256 == 0) {
      int kind = next() % 4;
      for (size_t i = 0; i < room; i += 8) {
        unsigned long long bytes = kind == 0 ? 0 : kind == 1 ? ~0ull : next();
        memcpy(in + i, &bytes, 8);
      }
    }
    /* Every size up to 600 comes often, and each power of two is as likely as the next. */
    size_t len = calls % 2 ? next() % 600 : next() % (1ull << (next() % 21));
    size_t off = next() % 64;
    if (len + off > room) off = room - len;
    const unsigned char *buf = calls % 3 ? in + room - len - (calls % 3 == 1 ? 0 : off) : in + off * (calls % 2);
    unsigned long start = next() >> (next() % 64);
    if (calls % 5 == 0) start = NAME(0, 0, 0);
    /* zlib's own adler32_z reads the byte of a null buffer of size 1. */
    if (calls % 1000 == 7 && len != 1) buf = 0;
    unsigned long old = NAME(start, buf, len), new = kinship_new(start, buf, len);
    if (old != new) {
      printf("DIFFERENT after %lu calls: start %#lx, size %zu, %s: %#lx, not %#lx\n", calls, start, len, buf ? "a buffer" : "null", new, old);
      return 1;
    }
  }
  printf("%lu calls the same\n", calls);
  return 0;
}
