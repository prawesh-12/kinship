#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

#define TARGET __attribute__((target("avx2,pclmul,vpclmulqdq,bmi,bmi2"), optimize("Os")))
#define INLINE static inline __attribute__((always_inline)) TARGET

typedef uint64_t __attribute__((aligned(1), may_alias)) unaligned64;
typedef uint32_t __attribute__((aligned(1), may_alias)) unaligned32;

struct crc_tables {
    uint64_t fold128[2], fold64[2], fold32[2], fold16[2];
    uint64_t barrett[2];
    uint8_t shift[48];
};

static const struct crc_tables tables __attribute__((aligned(16))) = {
    {0x33fff533, 0x910eeec1},
    {0x8f352d95, 0x1d9513d7},
    {0xf1da05aa, 0x81256527},
    {0xae689191, 0xccaa009e},
    /* inverse of the polynomial mod x^64, then the polynomial */
    {0xb4e5b025f7011641, 0x1db710641},
    {128, 128, 128, 128, 128, 128, 128, 128,
     128, 128, 128, 128, 128, 128, 128, 128,
     0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
     128, 128, 128, 128, 128, 128, 128, 128,
     128, 128, 128, 128, 128, 128, 128, 128}
};

INLINE __m128i load16(const void *p) {
    return _mm_loadu_si128((const __m128i *)p);
}

INLINE __m256i load32(const void *p) {
    return _mm256_loadu_si256((const __m256i *)p);
}

INLINE __m256i both_lanes(const uint64_t *k) {
    return _mm256_broadcastsi128_si256(load16(k));
}

INLINE __m128i fold_xmm(__m128i x, __m128i k, __m128i next) {
    return _mm_xor_si128(_mm_xor_si128(_mm_clmulepi64_si128(x, k, 0x00), next),
                         _mm_clmulepi64_si128(x, k, 0x11));
}

INLINE __m256i fold_ymm(__m256i y, __m256i k, __m256i next) {
    return _mm256_xor_si256(
        _mm256_xor_si256(_mm256_clmulepi64_epi128(y, k, 0x00), next),
        _mm256_clmulepi64_epi128(y, k, 0x11));
}

TARGET unsigned long kinship_new(unsigned long crc, const unsigned char *buf, unsigned long len) {
    if (buf == NULL)
        return 0;
    if (len == 0)
        return (uint32_t)crc;

    const struct crc_tables *t = &tables;
    /* hide the address, or gcc emits second copies of the constants */
    __asm__("" : "+r"(t));

    uint32_t c = ~(uint32_t)crc;
    uint32_t spill = 0;
    const __m128i start = _mm_cvtsi32_si128((int)c);
    const __m128i k16 = load16(t->fold16);
    __m128i x;

    if (len < 16) {
        uint64_t low, high = 0;
        if (len >= 8) {
            low = *(const unaligned64 *)buf;
            /* at len 8 the shift is 0 and the shuffle drops high */
            high = *(const unaligned64 *)(buf + len - 8) >> ((0 - 8 * len) & 63);
        } else if (len >= 4) {
            low = *(const unaligned32 *)buf
                | (uint64_t)*(const unaligned32 *)(buf + len - 4) << (8 * len - 32);
        } else {
            unsigned long mid = len >> 1;
            low = (uint32_t)buf[0]
                | (uint32_t)buf[mid] << (8 * mid)
                | (uint32_t)buf[len - 1] << (8 * (len - 1));
            /* CRC bytes that the short input does not reach */
            spill = c >> (8 * len);
        }
        x = _mm_xor_si128(_mm_set_epi64x((long long)high, (long long)low), start);
        x = _mm_shuffle_epi8(x, load16(t->shift + len));
    } else {
        /* take the odd bytes first, padded with leading zeros,
           so the rest is whole 16-byte blocks */
        unsigned long odd = len & 15;
        __m128i head = _mm_shuffle_epi8(_mm_xor_si128(load16(buf), start),
                                        load16(t->shift + odd));
        __m128i carry = _mm_shuffle_epi8(start, load16(t->shift + 16 + odd));
        x = fold_xmm(head, k16, _mm_xor_si128(carry, load16(buf + odd)));
        buf += odd + 16;
        len = (len & ~15UL) - 16;

        if (len & 16) {
            x = fold_xmm(x, k16, load16(buf));
            buf += 16;
        }

        /* bit 4 of len may stay set from here on, the loops ignore it */
        if (len >= 32) {
            const __m256i k32 = both_lanes(t->fold32);
            __m256i y0 = _mm256_inserti128_si256(_mm256_setzero_si256(), x, 1);
            if (len >= 96) {
                const __m256i k128 = both_lanes(t->fold128);
                const __m256i k64 = both_lanes(t->fold64);
                __m256i y1 = load32(buf);
                __m256i y2 = load32(buf + 32);
                __m256i y3 = load32(buf + 64);
                buf += 96;
                len -= 96;
                while (len >= 128) {
                    y0 = fold_ymm(y0, k128, load32(buf));
                    y1 = fold_ymm(y1, k128, load32(buf + 32));
                    y2 = fold_ymm(y2, k128, load32(buf + 64));
                    y3 = fold_ymm(y3, k128, load32(buf + 96));
                    buf += 128;
                    len -= 128;
                    /* keeps gcc from adding a second set of loop counters */
                    __asm__("" : "+r"(buf), "+r"(len));
                }
                y2 = fold_ymm(y0, k64, y2);
                y3 = fold_ymm(y1, k64, y3);
                y0 = fold_ymm(y2, k32, y3);
            }
            while (len >= 32) {
                y0 = fold_ymm(y0, k32, load32(buf));
                buf += 32;
                len -= 32;
                __asm__("" : "+r"(buf), "+r"(len));
            }
            x = fold_xmm(_mm256_castsi256_si128(y0), k16,
                         _mm256_extracti128_si256(y0, 1));
        }
    }

    const __m128i barrett = load16(t->barrett);
    x = _mm_xor_si128(_mm_clmulepi64_si128(x, k16, 0x10), _mm_srli_si128(x, 8));
    __m128i q = _mm_clmulepi64_si128(x, barrett, 0x00);
    q = _mm_clmulepi64_si128(q, barrett, 0x10);
    c = (uint32_t)_mm_extract_epi32(_mm_xor_si128(q, x), 2);
    return (uint32_t)~(c ^ spill);
}
