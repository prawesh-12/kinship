#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

#define BASE 65521U

static const int8_t weights[64] __attribute__((aligned(32))) = {
    64, 63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 51, 50, 49,
    48, 47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33,
    32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17,
    16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1
};

__attribute__((target("avx2,avxvnni,bmi2")))
unsigned long kinship_new(unsigned long adler, const unsigned char *buf, unsigned long len) {
    unsigned long sum2 = (adler >> 16) & 0xffff;
    adler &= 0xffff;

    /* One subtraction only: the original can return an unreduced sum2 here. */
    if (len == 1) {
        adler += buf[0];
        if (adler >= BASE) adler -= BASE;
        sum2 += adler;
        if (sum2 >= BASE) sum2 -= BASE;
        return adler | (sum2 << 16);
    }

    if (buf == NULL) return 1UL;

    if (len < 16) {
        /* Without the pragma, gcc may peel all 15 rounds and break the size limit. */
#pragma GCC unroll 1
        while (len) {
            adler += *buf++;
            sum2 += adler;
            len--;
        }
        if (adler >= BASE) adler -= BASE;
        sum2 = (uint32_t)sum2 % BASE;
        return adler | (sum2 << 16);
    }

    const __m256i zero = _mm256_setzero_si256();
    const __m256i w_high = _mm256_load_si256((const __m256i *)weights);
    const __m256i w_low = _mm256_load_si256((const __m256i *)(weights + 32));

    do {
        /* 2 MiB keeps the 32-bit lanes of dot from overflowing.
           A split always leaves more than 1 MiB for the next round. */
        unsigned long n = len > (1UL << 21) ? (1UL << 20) : len;
        unsigned long rest = n;
        const unsigned char *end = buf + n;
        __m256i s1 = _mm256_zextsi128_si256(_mm_cvtsi64_si128((long long)adler));
        __m256i s2 = _mm256_zextsi128_si256(_mm_cvtsi64_si128((long long)sum2));
        __m256i dot = zero, tail;

        if (n < 32) {
            /* Right-align the bytes behind zeros, so the weights fit any length. */
            __m128i index = _mm_sub_epi8(_mm_set1_epi8((char)n),
                                         _mm256_castsi256_si128(w_low));
            __m128i first = _mm_shuffle_epi8(
                _mm_loadu_si128((const __m128i *)buf), index);
            tail = _mm256_inserti128_si256(_mm256_castsi128_si256(first),
                _mm_loadu_si128((const __m128i *)(end - 16)), 1);
        } else {
            const unsigned char *stop = buf + (n & ~63UL);
            __m256i s1_sums = zero;

            while (buf != stop) {
                __m256i a = _mm256_loadu_si256((const __m256i *)buf);
                __m256i b = _mm256_loadu_si256((const __m256i *)(buf + 32));
                __m256i block = _mm256_dpbusd_avx_epi32(zero, a, w_high);
                block = _mm256_dpbusd_avx_epi32(block, b, w_low);
                s1_sums = _mm256_add_epi64(s1_sums, s1);
                s1 = _mm256_add_epi64(s1, _mm256_add_epi64(
                    _mm256_sad_epu8(a, zero), _mm256_sad_epu8(b, zero)));
                dot = _mm256_add_epi32(dot, block);
                buf += 64;
            }
            s2 = _mm256_add_epi64(s2, _mm256_slli_epi64(s1_sums, 6));

            /* If no 32-byte block is left, reread the last one and mask it to zero. */
            unsigned long half = n & 32;
            __m256i half_size = _mm256_set1_epi32((int)half);
            __m256i a = _mm256_and_si256(_mm256_cmpgt_epi32(half_size, zero),
                _mm256_loadu_si256((const __m256i *)(buf + half - 32)));
            s2 = _mm256_add_epi64(s2, _mm256_mul_epu32(s1, half_size));
            s1 = _mm256_add_epi64(s1, _mm256_sad_epu8(a, zero));
            dot = _mm256_dpbusd_avx_epi32(dot, a, w_low);

            /* Reread the last 32 bytes and drop the ones already counted. */
            rest = n & 31;
            tail = _mm256_andnot_si256(
                _mm256_cmpgt_epi8(w_low, _mm256_set1_epi8((char)rest)),
                _mm256_loadu_si256((const __m256i *)(end - 32)));
        }

        s2 = _mm256_add_epi64(s2,
            _mm256_mul_epu32(s1, _mm256_set1_epi32((int)rest)));
        s1 = _mm256_add_epi64(s1, _mm256_sad_epu8(tail, zero));
        dot = _mm256_dpbusd_avx_epi32(dot, tail, w_low);
        s2 = _mm256_add_epi64(s2, _mm256_add_epi64(
            _mm256_blend_epi32(dot, zero, 0xAA), _mm256_srli_epi64(dot, 32)));

        __m256i pairs = _mm256_add_epi64(_mm256_unpacklo_epi64(s1, s2),
                                         _mm256_unpackhi_epi64(s1, s2));
        __m128i sums = _mm_add_epi64(_mm256_castsi256_si128(pairs),
                                     _mm256_extracti128_si256(pairs, 1));
        adler = (uint32_t)_mm_cvtsi128_si64(sums) % BASE;
        sum2 = (uint64_t)_mm_extract_epi64(sums, 1) % BASE;

        buf = end;
        len -= n;
    } while (len);

    return adler | (sum2 << 16);
}
