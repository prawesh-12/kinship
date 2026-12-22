/* Guest program: keeps growing live state and calls pack() on it, with sizes like real traffic: mostly small, some empty, a few large. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <fcntl.h>
#include <unistd.h>
#include <termios.h>
struct ctx { uint32_t crc; uint32_t calls; uint64_t bytes; };
#ifdef REAL /* zlib exactly as the distribution ships it */
unsigned long adler32_z(unsigned long, const uint8_t *, unsigned long);
#define FUNCTION adler32_z
#else
long pack(struct ctx *, const uint8_t *, long, char *);
#define FUNCTION pack
#endif
int main(void) {
  int fd = open("/dev/ttyS0", O_RDWR); struct termios t; tcgetattr(fd, &t); cfmakeraw(&t); tcsetattr(fd, TCSANOW, &t);
  struct ctx c = {0}; uint32_t r = 12345; static uint8_t *kept[256];
  dprintf(fd, "pack %p\n", (void *)FUNCTION);
  sleep(1);
  for (unsigned k = 0;; k++) {
    r ^= r << 13; r ^= r >> 17; r ^= r << 5;
    long n = r % 20 == 0 ? 0 : r % 20 == 1 ? 65536 + r / 32 % 30000 : 1 + r / 32 % 4000;
    uint8_t *in = malloc(n + 1); for (long i = 0; i < n; i++) in[i] = r >> (i % 24) ^ i * 31;
    char *out = malloc(2 * n + 1);
#ifdef REAL
    c.crc = adler32_z(c.crc, in, n); c.calls++;
#else
    long w = pack(&c, in, n, out); out[w] = 0;
#endif
    free(kept[k % 256]); kept[k % 256] = in; if (k % 3) free(out);
  }
}
