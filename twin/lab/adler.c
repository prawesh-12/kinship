/* Candidate replacements for zlib's own adler32_z, using 16-byte instructions. No data outside the code: constants come from registers. */
#include <stdint.h>
#include <tmmintrin.h>
#define K(name, value) uint64_t name = value; __asm__("" : "+r"(name))
__attribute__((target("ssse3"), aligned(64))) unsigned long adler32_z_new(unsigned long adler, const uint8_t *p, unsigned long n) {
  uint32_t a = adler & 0xffff, b = adler >> 16 & 0xffff;
  if (!p) return 1;
#ifdef BAD_LATE      /* reduces far too rarely: the 32-bit sums overflow, but only on larger buffers */
  const unsigned long most = 1 << 20;
#else
  const unsigned long most = 5552;
#endif
  K(hi, 0x090a0b0c0d0e0f10ull); K(lo, 0x0102030405060708ull); K(one, 0x0001000100010001ull);
  __m128i w = _mm_unpacklo_epi64(_mm_cvtsi64_si128(hi), _mm_cvtsi64_si128(lo)), ones = _mm_unpacklo_epi64(_mm_cvtsi64_si128(one), _mm_cvtsi64_si128(one)), z = _mm_setzero_si128();
  while (n >= 16) {
    unsigned long k = (n < most ? n : most) & ~15ul; n -= k; __m128i s = z, t = z, u = z; uint32_t rounds = k / 16; b += a * k;
    while (rounds--) { __m128i v = _mm_loadu_si128((const void *)p); p += 16; u = _mm_add_epi32(u, s); s = _mm_add_epi32(s, _mm_sad_epu8(v, z)); t = _mm_add_epi32(t, _mm_madd_epi16(_mm_maddubs_epi16(v, w), ones)); }
    u = _mm_add_epi32(u, _mm_shuffle_epi32(u, 0x4e)); s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0x4e)); t = _mm_add_epi32(t, _mm_shuffle_epi32(t, 0x4e)); t = _mm_add_epi32(t, _mm_shuffle_epi32(t, 0xb1));
    a += _mm_cvtsi128_si32(s); b += 16 * (uint32_t)_mm_cvtsi128_si32(u) + _mm_cvtsi128_si32(t); a %= 65521; b %= 65521; }
  while (n--) { a += *p++; b += a; __asm__(""); }
#ifdef BAD_FINAL     /* forgets the last reduction of the first sum */
  return a | (unsigned long)(b % 65521) << 16;
#else
  return a % 65521 | (unsigned long)(b % 65521) << 16;
#endif
}
