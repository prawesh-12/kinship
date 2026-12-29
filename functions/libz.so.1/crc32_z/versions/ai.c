#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

/* gcc spells the pclmulqdq extension "pclmul" */
#define CRC_TARGET __attribute__((target("avx2,sse4.1,ssse3,bmi2,pclmul,vpclmulqdq")))
#define CRC_INLINE static inline __attribute__((always_inline)) CRC_TARGET

typedef uint64_t __attribute__((may_alias, aligned(1))) u64_unaligned;
typedef uint32_t __attribute__((may_alias, aligned(1))) u32_unaligned;

/* Pairs for folding by 128, 64, 32 and 16 bytes, then the Barrett pair. */
static const uint64_t fold_keys[10] __attribute__((aligned(16))) = {
    0x33fff533, 0x910eeec1,
    0x8f352d95, 0x1d9513d7,
    0xf1da05aa, 0x81256527,
    0xae689191, 0xccaa009e,
    0xb4e5b025f7011641ULL, 0x1db710641ULL
};

static const uint8_t shift_masks[48] __attribute__((aligned(16))) = {
    255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    255, 255, 255, 255, 255, 255, 255, 255,
    255, 255, 255, 255, 255, 255, 255, 255
};

CRC_INLINE __m128i load16(const void *p)
{
    return _mm_loadu_si128((const __m128i *)p);
}

CRC_INLINE __m256i load32(const void *p)
{
    return _mm256_loadu_si256((const __m256i *)p);
}

/* volatile stops gcc from building a constant that needs 32-byte alignment */
CRC_INLINE __m256i wide_key(int i)
{
    __m128i k = *(const volatile __m128i *)(fold_keys + i);
    return _mm256_broadcastsi128_si256(k);
}

CRC_INLINE __m256i fold_wide(__m256i x, __m256i k, __m256i next)
{
    __m256i lo = _mm256_clmulepi64_epi128(x, k, 0x00);
    __m256i hi = _mm256_clmulepi64_epi128(x, k, 0x11);
    return _mm256_xor_si256(_mm256_xor_si256(lo, next), hi);
}

CRC_INLINE __m128i fold(__m128i x, __m128i k, __m128i next)
{
    __m128i lo = _mm_clmulepi64_si128(x, k, 0x00);
    __m128i hi = _mm_clmulepi64_si128(x, k, 0x11);
    return _mm_xor_si128(_mm_xor_si128(lo, next), hi);
}

CRC_INLINE uint32_t barrett(__m128i x)
{
    __m128i k = _mm_load_si128((const __m128i *)(fold_keys + 8));
    __m128i q = _mm_clmulepi64_si128(x, k, 0x00);
    q = _mm_clmulepi64_si128(q, k, 0x10);
    return (uint32_t)_mm_extract_epi32(_mm_xor_si128(q, x), 2);
}

CRC_INLINE uint32_t reduce16(__m128i x, __m128i k)
{
    return barrett(_mm_xor_si128(_mm_clmulepi64_si128(x, k, 0x10),
                                 _mm_srli_si128(x, 8)));
}

CRC_TARGET
unsigned long kinship_new(unsigned long crc, const unsigned char *buf, unsigned long len)
{
    if (!buf)
        return 0;
    if (!len)
        return (uint32_t)crc;

    uint32_t c = ~(uint32_t)crc;
    __m128i k16, x;

    if (len < 8) {
        uint64_t v;
        uint32_t rest = 0;
        if (len >= 4) {
            v = *(const u32_unaligned *)buf
              | (uint64_t)*(const u32_unaligned *)(buf + len - 4) << (8 * (len - 4));
        } else {
            v = buf[0]
              | (uint32_t)buf[len >> 1] << (8 * (len >> 1))
              | (uint32_t)buf[len - 1] << (8 * (len - 1));
            rest = c >> (8 * len);
        }
        v = (v ^ c) << (64 - 8 * len);
        return (uint32_t)~(barrett(_mm_cvtsi64_si128((long long)v)) ^ rest);
    }

    k16 = _mm_load_si128((const __m128i *)(fold_keys + 6));

    if (len < 16) {
        uint64_t lo = *(const u64_unaligned *)buf ^ c;
        uint64_t hi = *(const u64_unaligned *)(buf + len - 8) >> (8 * (15 - len)) >> 8;
        x = _mm_set_epi64x((long long)hi, (long long)lo);
        x = _mm_shuffle_epi8(x, load16(shift_masks + len));
        return (uint32_t)~reduce16(x, k16);
    }

    x = _mm_cvtsi32_si128((int)c);

    if (len < 32) {
        x = _mm_xor_si128(x, load16(buf));
        buf += 16;
        len -= 16;
    } else {
        __m256i y0 = _mm256_xor_si256(_mm256_zextsi128_si256(x), load32(buf));
        if (len < 64) {
            buf += 32;
            len -= 32;
        } else {
            __m256i y1 = load32(buf + 32);
            __m256i k32 = wide_key(4);
            if (len < 128) {
                buf += 64;
                len -= 64;
            } else {
                __m256i y2 = load32(buf + 64);
                __m256i y3 = load32(buf + 96);
                __m256i k128 = wide_key(0);
                __m256i k64 = wide_key(2);
                buf += 128;
                len -= 128;
                while (len >= 128) {
                    y0 = fold_wide(y0, k128, load32(buf));
                    y1 = fold_wide(y1, k128, load32(buf + 32));
                    y2 = fold_wide(y2, k128, load32(buf + 64));
                    y3 = fold_wide(y3, k128, load32(buf + 96));
                    buf += 128;
                    len -= 128;
                }
                y0 = fold_wide(y0, k64, y2);
                y1 = fold_wide(y1, k64, y3);
                if (len >= 64) {
                    y0 = fold_wide(y0, k64, load32(buf));
                    y1 = fold_wide(y1, k64, load32(buf + 32));
                    buf += 64;
                    len -= 64;
                }
            }
            y0 = fold_wide(y0, k32, y1);
            if (len >= 32) {
                y0 = fold_wide(y0, k32, load32(buf));
                buf += 32;
                len -= 32;
            }
        }
        x = fold(_mm256_castsi256_si128(y0), k16, _mm256_extracti128_si256(y0, 1));
        if (len >= 16) {
            x = fold(x, k16, load16(buf));
            buf += 16;
            len -= 16;
        }
    }

    if (len) {
        /* The last 16 bytes overlap input already folded, the blend drops the overlap. */
        __m128i last = load16(buf + len - 16);
        __m128i keep = load16(shift_masks + 16 + len);
        __m128i head = _mm_shuffle_epi8(x, load16(shift_masks + len));
        __m128i tail = _mm_blendv_epi8(_mm_shuffle_epi8(x, keep), last, keep);
        x = fold(head, k16, tail);
    }
    return (uint32_t)~reduce16(x, k16);
}
