/* CRC-32 with PCLMULQDQ. It folds 64 bytes at a time, as in Intel's paper "Fast CRC Computation for Generic Polynomials
   Using PCLMULQDQ Instruction", for the reflected polynomial 0xEDB88320. The rest, and every short input, is reduced 8
   bytes at a time (Barrett reduction). */
#include <immintrin.h>
#include <stdint.h>

#define CLMUL __attribute__((target("pclmul"))) static inline

typedef uint64_t __attribute__((may_alias, aligned(1))) eight;
typedef uint32_t __attribute__((may_alias, aligned(1))) four;
typedef uint16_t __attribute__((may_alias, aligned(1))) two;

/* The remainder after 8 more bytes. The previous remainder is already mixed into them. */
CLMUL uint32_t reduce(uint64_t bytes) {
    /* floor(x^95 / P) and P, both reflected. */
    const __m128i by = _mm_set_epi64x(0x1db710641, (long long)0xb4e5b025f7011641);
    __m128i t = _mm_clmulepi64_si128(_mm_cvtsi64_si128((long long)bytes), by, 0x00);
    t = _mm_clmulepi64_si128(t, by, 0x10);
    return (uint32_t)_mm_cvtsi128_si32(_mm_srli_si128(t, 8));
}

CLMUL __m128i fold(__m128i lane, __m128i by, __m128i next) {
    __m128i low = _mm_clmulepi64_si128(lane, by, 0x00);
    __m128i high = _mm_clmulepi64_si128(lane, by, 0x11);
    return _mm_xor_si128(_mm_xor_si128(low, high), next);
}

__attribute__((target("pclmul")))
unsigned long kinship_new(unsigned long crc, const unsigned char *buf, unsigned long len) {
    if (!buf) {
        return 0;
    }
    uint32_t c = ~(uint32_t)crc;

    if (len >= 64) {
        const __m128i by64 = _mm_set_epi64x(0x1c6e41596, 0x154442bd4);
        const __m128i by16 = _mm_set_epi64x(0x0ccaa009e, 0x1751997d0);
        const __m128i *at = (const __m128i *)buf;
        __m128i a = _mm_xor_si128(_mm_loadu_si128(at), _mm_cvtsi32_si128((int)c));
        __m128i b = _mm_loadu_si128(at + 1);
        __m128i d = _mm_loadu_si128(at + 2);
        __m128i e = _mm_loadu_si128(at + 3);
        at += 4;
        len -= 64;
        while (len >= 64) {
            a = fold(a, by64, _mm_loadu_si128(at));
            b = fold(b, by64, _mm_loadu_si128(at + 1));
            d = fold(d, by64, _mm_loadu_si128(at + 2));
            e = fold(e, by64, _mm_loadu_si128(at + 3));
            at += 4;
            len -= 64;
        }
        a = fold(a, by16, b);
        a = fold(a, by16, d);
        a = fold(a, by16, e);
        while (len >= 16) {
            a = fold(a, by16, _mm_loadu_si128(at));
            at += 1;
            len -= 16;
        }
        c = reduce((uint64_t)_mm_cvtsi128_si64(a));
        c = reduce((uint64_t)_mm_cvtsi128_si64(_mm_srli_si128(a, 8)) ^ c);
        buf = (const unsigned char *)at;
    }

    while (len >= 8) {
        c = reduce(*(const eight *)buf ^ c);
        buf += 8;
        len -= 8;
    }
    if (len) {
        uint64_t last = 0;
        unsigned bits = 0;
        if (len & 4) {
            last = *(const four *)buf;
            buf += 4;
            bits = 32;
        }
        if (len & 2) {
            last |= (uint64_t)*(const two *)buf << bits;
            buf += 2;
            bits += 16;
        }
        if (len & 1) {
            last |= (uint64_t)*buf << bits;
            bits += 8;
        }
        /* Treats fewer than 8 bytes as if zeros came before them. */
        c = reduce((last ^ c) << (64 - bits)) ^ (uint32_t)((uint64_t)c >> bits);
    }
    return (uint32_t)~c;
}
