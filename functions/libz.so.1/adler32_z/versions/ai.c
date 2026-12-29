#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

#define BASE 65521U

typedef uint32_t __attribute__((may_alias, aligned(1))) unaligned_u32;
typedef uint64_t __attribute__((may_alias, aligned(1))) unaligned_u64;

/* A byte with n bytes left (itself included) has weight n - 1, at weights[128 - n]. */
static const int8_t weights[128] __attribute__((aligned(16))) = {
    127,126,125,124,123,122,121,120,119,118,117,116,115,114,113,112,
    111,110,109,108,107,106,105,104,103,102,101,100, 99, 98, 97, 96,
     95, 94, 93, 92, 91, 90, 89, 88, 87, 86, 85, 84, 83, 82, 81, 80,
     79, 78, 77, 76, 75, 74, 73, 72, 71, 70, 69, 68, 67, 66, 65, 64,
     63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 51, 50, 49, 48,
     47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32,
     31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16,
     15, 14, 13, 12, 11, 10,  9,  8,  7,  6,  5,  4,  3,  2,  1,  0
};

__attribute__((target("avx2,avxvnni,bmi2")))
unsigned long kinship_new(unsigned long adler, const unsigned char *buf, unsigned long len)
{
    uint64_t a = adler & 0xffff;
    uint64_t b = (adler >> 16) & 0xffff;

    if (len == 1) {
        /* One subtraction only: an out-of-range start can leave b >= BASE, as in the original. */
        a += buf[0];
        if (a >= BASE) a -= BASE;
        b += a;
        if (b >= BASE) b -= BASE;
        return a | (b << 16);
    }

    if (buf == NULL) return 1UL;

    if (len < 32) {
        const __m128i zero = _mm_setzero_si128();
        const __m128i last_weights = _mm_loadu_si128((const __m128i *)(weights + 112));
        __m128i sum, weighted;

        if (len < 4) {
            while (len--) {
                a += *buf++;
                b += a;
            }
            return (a % BASE) | ((b % BASE) << 16);
        }

        if (len >= 16) {
            __m128i head = _mm_loadu_si128((const __m128i *)buf);
            __m128i tail = _mm_loadu_si128((const __m128i *)(buf + len - 16));
            __m128i head_weights = _mm_loadu_si128((const __m128i *)(weights + 128 - len));
            /* Drop the tail bytes that head already holds. */
            tail = _mm_and_si128(tail,
                _mm_cmpgt_epi8(_mm_set1_epi8((char)(len - 16)), last_weights));
            sum = _mm_add_epi32(_mm_sad_epu8(head, zero), _mm_sad_epu8(tail, zero));
            weighted = _mm_dpbusd_avx_epi32(zero, head, head_weights);
            weighted = _mm_dpbusd_avx_epi32(weighted, tail, last_weights);
        } else {
            uint64_t low = 0, high;
            if (len >= 8) {
                high = *(const unaligned_u64 *)(buf + len - 8);
                /* Two shifts, because len 8 needs a shift by 64. */
                low = (*(const unaligned_u64 *)buf << (8 * (15 - len))) << 8;
            } else {
                high = ((uint64_t)*(const unaligned_u32 *)(buf + len - 4) << 32)
                     | ((uint64_t)*(const unaligned_u32 *)buf << (64 - 8 * len));
            }
            __m128i bytes = _mm_set_epi64x((long long)high, (long long)low);
            sum = _mm_sad_epu8(bytes, zero);
            weighted = _mm_dpbusd_avx_epi32(zero, bytes, last_weights);
        }

        __m128i totals = _mm_hadd_epi32(sum, weighted);
        totals = _mm_hadd_epi32(totals, totals);
        uint64_t both = (uint64_t)_mm_cvtsi128_si64(totals);
        uint64_t byte_sum = (uint32_t)both;
        b += a * len + byte_sum + (both >> 32);
        a += byte_sum;
        return (a % BASE) | ((b % BASE) << 16);
    }

    /* Hide the table and the 1 from gcc, or it folds them into 32-byte aligned constants. */
    const int8_t *table = weights;
    int one = 1;
    __asm__("" : "+r"(table));
    __asm__("" : "+r"(one));

    const __m256i zero = _mm256_setzero_si256();
    const __m256i w3 = _mm256_loadu_si256((const __m256i *)(table + 96));

    do {
        /* 65536 is the largest power of two that keeps the 32-bit totals from wrapping. */
        uint64_t chunk = len > 65536 ? 65536 : len;
        uint64_t blocks = chunk >> 7;
        uint64_t rest = chunk & 127;
        __m256i sum = zero, weighted = zero, prefix = zero, carried = zero;

        len -= chunk;
        b += a * chunk;

        if (blocks) {
            const __m256i ones = _mm256_set1_epi8((char)one);
            const __m256i w0 = _mm256_loadu_si256((const __m256i *)table);
            const __m256i w1 = _mm256_loadu_si256((const __m256i *)(table + 32));
            const __m256i w2 = _mm256_loadu_si256((const __m256i *)(table + 64));
            do {
                __m256i v0 = _mm256_loadu_si256((const __m256i *)buf);
                __m256i v1 = _mm256_loadu_si256((const __m256i *)(buf + 32));
                __m256i v2 = _mm256_loadu_si256((const __m256i *)(buf + 64));
                __m256i v3 = _mm256_loadu_si256((const __m256i *)(buf + 96));
                /* Fresh accumulators per block keep the slow dpbusd out of the loop-carried chain. */
                __m256i block_sum = _mm256_sad_epu8(v0, zero);
                __m256i block_weighted = _mm256_dpbusd_avx_epi32(zero, v0, w0);
                block_sum = _mm256_dpbusd_avx_epi32(block_sum, v1, ones);
                block_weighted = _mm256_dpbusd_avx_epi32(block_weighted, v1, w1);
                block_sum = _mm256_dpbusd_avx_epi32(block_sum, v2, ones);
                block_weighted = _mm256_dpbusd_avx_epi32(block_weighted, v2, w2);
                block_sum = _mm256_dpbusd_avx_epi32(block_sum, v3, ones);
                block_weighted = _mm256_dpbusd_avx_epi32(block_weighted, v3, w3);
                prefix = _mm256_add_epi32(prefix, sum);
                sum = _mm256_add_epi32(sum, block_sum);
                weighted = _mm256_add_epi32(weighted, block_weighted);
                buf += 128;
            } while (--blocks);
            carried = _mm256_mullo_epi32(sum, _mm256_set1_epi32((int)rest));
        }

        while (rest >= 32) {
            __m256i v = _mm256_loadu_si256((const __m256i *)buf);
            __m256i w = _mm256_loadu_si256((const __m256i *)(table + 128 - rest));
            sum = _mm256_add_epi32(sum, _mm256_sad_epu8(v, zero));
            weighted = _mm256_dpbusd_avx_epi32(weighted, v, w);
            buf += 32;
            rest -= 32;
        }

        /* At least 32 bytes came before the end, so step back and mask out the counted ones. */
        buf += rest;
        __m256i tail = _mm256_loadu_si256((const __m256i *)(buf - 32));
        tail = _mm256_and_si256(tail,
            _mm256_cmpgt_epi8(_mm256_set1_epi8((char)rest), w3));
        sum = _mm256_add_epi32(sum, _mm256_sad_epu8(tail, zero));
        weighted = _mm256_dpbusd_avx_epi32(weighted, tail, w3);
        weighted = _mm256_add_epi32(weighted, carried);

        __m256i pairs = _mm256_hadd_epi32(_mm256_hadd_epi32(sum, weighted),
                                          _mm256_hadd_epi32(prefix, prefix));
        __m128i totals = _mm_add_epi32(_mm256_castsi256_si128(pairs),
                                       _mm256_extracti128_si256(pairs, 1));
        uint64_t both = (uint64_t)_mm_cvtsi128_si64(totals);
        uint64_t byte_sum = (uint32_t)both;
        uint64_t prefix_sum = (uint32_t)_mm_extract_epi32(totals, 2);

        b += byte_sum + (both >> 32) + (prefix_sum << 7);
        a += byte_sum;
        a %= BASE;
        b %= BASE;
    } while (len);

    return a | (b << 16);
}
