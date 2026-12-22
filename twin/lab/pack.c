/* The function under test: hex-encode a buffer, fold it into a running CRC32C, and count the call.
   Built five ways. OLD is what the guest ships with; the others are candidate replacements. */
#include <stdint.h>
struct ctx { uint32_t crc; uint32_t calls; uint64_t bytes; };
#define FN __attribute__((aligned(64), noinline, target("sse4.2"))) long
static inline __attribute__((always_inline)) uint64_t hex4(uint32_t v) { /* 4 bytes -> 8 hex characters */
  uint64_t x = v; x = (x | x << 16) & 0x0000ffff0000ffffull; x = (x | x << 8) & 0x00ff00ff00ff00ffull;
  x = ((x >> 4) & 0x000f000f000f000full) | (x & 0x000f000f000f000full) << 8;
  uint64_t big = ((x + 0x0606060606060606ull) >> 4) & 0x0101010101010101ull;
  return x + 0x3030303030303030ull + big * 39;
}
FN pack(struct ctx *c, const uint8_t *in, long n, char *out) {
#if defined(OLD) || defined(SAME)
  uint32_t crc = ~c->crc;
  for (long i = 0; i < n; i++) {
    crc ^= in[i];
    for (int b = 0; b < 8; b++) crc = crc & 1 ? crc >> 1 ^ 0x82f63b78u : crc >> 1;
    int h = in[i] >> 4, l = in[i] & 15;
    out[2 * i] = h < 10 ? '0' + h : 'a' + h - 10; out[2 * i + 1] = l < 10 ? '0' + l : 'a' + l - 10;
  }
#else
# ifdef BAD_EMPTY            /* returns early for an empty buffer and forgets that the call still counts */
  if (n == 0) return 0;
# endif
# ifdef BAD_LENGTH           /* keeps the index in 16 bits: right for every buffer under 64 KiB */
  typedef uint16_t idx; n = (uint16_t)n + (n >> 16 ? 0 : 0);
# else
  typedef long idx;
# endif
  uint64_t crc = (uint32_t)~c->crc; long i = 0;
  for (; i + 8 <= n; i += 8) {
    uint64_t v; __builtin_memcpy(&v, in + i, 8); crc = __builtin_ia32_crc32di(crc, v);
    uint64_t a = hex4((uint32_t)v), b = hex4((uint32_t)(v >> 32));
    __builtin_memcpy(out + 2 * i, &a, 8); __builtin_memcpy(out + 2 * i + 8, &b, 8);
  }
  for (; i < n; i++) {
    crc = __builtin_ia32_crc32qi((uint32_t)crc, in[i]);
# ifdef BAD_TAIL             /* upper-case letters in the last few bytes */
    int h = in[i] >> 4, l = in[i] & 15;
    out[2 * i] = h < 10 ? '0' + h : 'A' + h - 10; out[2 * i + 1] = l < 10 ? '0' + l : 'A' + l - 10;
# else
    uint64_t a = hex4(in[i]); __builtin_memcpy(out + 2 * i, &a, 2);
# endif
  }
#endif
  c->crc = ~(uint32_t)crc; c->calls++; c->bytes += n;
  return 2 * n;
}
