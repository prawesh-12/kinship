#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

typedef struct {
    uint64_t total;
    uint32_t ihv[5];
    unsigned char buffer[64];
    int found_collision, safe_hash, detect_coll, ubc_check, reduced_round_coll;
    void *callback;
    uint32_t ihv1[5], ihv2[5];
    uint32_t m1[80], m2[80];
    uint32_t states[80][5];
} SHA1_CTX;

extern void kinship_old(SHA1_CTX *ctx, const uint32_t block[16]);

#define I43 (1u << 0)
#define I44 (1u << 1)
#define I45 (1u << 2)
#define I46 (1u << 3)
#define I46_2 (1u << 4)
#define I47 (1u << 5)
#define I47_2 (1u << 6)
#define I48 (1u << 7)
#define I48_2 (1u << 8)
#define I49 (1u << 9)
#define I49_2 (1u << 10)
#define I50 (1u << 11)
#define I50_2 (1u << 12)
#define I51 (1u << 13)
#define I51_2 (1u << 14)
#define I52 (1u << 15)
#define II45 (1u << 16)
#define II46 (1u << 17)
#define II46_2 (1u << 18)
#define II47 (1u << 19)
#define II48 (1u << 20)
#define II49 (1u << 21)
#define II49_2 (1u << 22)
#define II50 (1u << 23)
#define II50_2 (1u << 24)
#define II51 (1u << 25)
#define II51_2 (1u << 26)
#define II52 (1u << 27)
#define II53 (1u << 28)
#define II54 (1u << 29)
#define II55 (1u << 30)
#define II56 (1u << 31)

/* A condition fails when bit (i - 32) of plane s is set. Planes: bit bi of W[t] ^ bit bj of W[t + d] ^ n,
   one per (bi, bj, d, n), 8 to a register; W[64] sits in the slot of W[32] and the planes rotate.
   Register 0 has 13 groups of 8, register 1 has 5, register 2 has 2. */
#define CONDS \
 X(0,44,I48|I51|I52|II45|II46|II50|II51) X(0,49,I46|II45|II50|II51|II55|II56) X(0,48,I45|I52|II49|II50|II54|II55) \
 X(0,47,I44|I51|II48|II49|II53|II54) X(0,46,I43|I50|II47|II48|II52|II53) X(0,45,I49|I52|II46|II47|II51|II52) \
 X(0,43,I47|I50|I51|II45|II49|II50) X(0,40,I44|I47|I48|II46|II47|II56) X(0,54,I51|II47|II50|II55|II56) \
 X(0,53,I50|II46|II49|II54|II55) X(0,52,I49|II45|II48|II53|II54) X(0,50,I47|II46|II51|II52|II56) \
 X(0,42,I46|I49|I50|II48|II49) X(0,41,I45|I48|I49|II47|II48) X(0,55,I52|II48|II51|II56) X(0,51,I48|II47|II52|II53) \
 X(0,58,II51|II54) X(0,57,II50|II53) X(0,56,II49|II52) X(0,59,II52) \
 X(1,47,I47|I49|I51|II45|II51|II56) X(1,46,I46|I48|I50|I52|II50|II55) X(1,45,I45|I47|I49|I51|II49|II54) \
 X(1,44,I44|I46|I48|I50|II48|II53) X(1,43,I43|I45|I47|I49|II47|II52) X(1,42,I44|I46|I48|I52|II46|II51) \
 X(1,41,I43|I45|I47|I51|II45|II50) X(1,50,I50|I52|II46|II48|II54) X(1,49,I49|I51|II45|II47|II53) \
 X(1,48,I48|I50|I52|II46|II52) X(1,40,I44|I46|I50|II49|II56) X(1,39,I43|I45|I49|II48|II55) \
 X(1,38,I44|I48|II47|II54|II56) X(1,37,I43|I47|II46|II53|II55) X(1,52,I52|II48|II50|II56) X(1,51,I51|II47|II49|II55) \
 X(1,56,II52|II54) X(1,55,II51|II53) X(1,54,II50|II52) X(1,53,II49|II51) \
 X(2,36,I46|I49|II45|II48) X(2,35,I45|I48|II47) X(2,39,I52|II51) X(2,38,I51|II50) X(2,37,I50|II49) \
 X(2,40,II52) X(2,57,II53) X(2,41,II53) X(2,58,II54) X(2,42,II54) X(2,59,II55) X(2,43,II55) X(2,60,II56) X(2,44,II56) \
 X(3,50,I50_2|II46_2) X(3,47,I47_2|II51_2) X(3,46,I46_2|II50_2) X(3,42,II46_2|II51_2) X(3,41,I51_2|II50_2) \
 X(3,40,I50_2|II49_2) X(3,48,I48_2) X(3,49,I49_2) X(3,39,I49_2) X(3,51,I51_2) X(3,53,II49_2) X(3,45,II49_2) \
 X(3,54,II50_2) X(3,55,II51_2) \
 X(4,45,I47_2|I49_2|I51_2) X(4,44,I46_2|I48_2|I50_2) X(4,48,I50_2|II46_2) X(4,47,I49_2|I51_2) X(4,46,I48_2|I50_2) \
 X(4,43,I47_2|I49_2) X(4,42,I46_2|I48_2) X(4,40,I46_2) X(4,41,I47_2) X(4,49,I51_2) X(4,51,II49_2) X(4,52,II50_2) \
 X(4,53,II51_2) \
 X(5,41,I48_2|II46_2|II51_2) X(5,40,I47_2|I51_2|II50_2) X(5,39,I46_2|I50_2|II49_2) X(5,36,I47_2|I50_2|II46_2) \
 X(5,63,I45|II45) X(5,44,I51_2|II49_2) X(5,37,I48_2|I51_2) X(5,35,I46_2|I49_2) X(5,61,I43) X(5,62,I44) \
 X(6,35,I51|II47) X(6,36,II48) X(6,37,II49) X(6,38,II50) X(6,39,II51) X(6,40,II52) X(6,41,II53) X(6,42,II54) \
 X(6,43,II55) X(6,44,II56) \
 X(7,61,I46_2|II46_2) X(7,62,I47_2) X(7,63,I48_2) \
 X(0,50,I49|I51|II45) X(0,49,I48|I50|I52) X(0,48,I47|I49|I51) X(0,47,I46|I48|I50) X(0,46,I45|I47|I49) \
 X(0,45,I44|I46|I48) X(0,44,I43|I45|I47) \
 X(1,59,I43) X(1,60,I44) X(1,35,I51_2) X(1,37,II49_2) X(1,38,II50_2) X(1,39,II51_2) \
 X(2,53,I52|II48|II49) X(2,51,I50|II46|II47) X(2,56,II51|II52) X(2,55,II50) X(2,58,II53) \
 X(3,40,I44|I46|II56) X(3,39,I43|I45|II55) X(3,38,I44|II54|II56) X(3,37,I43|II53|II55) X(3,36,II52|II54) \
 X(4,58,I43) X(4,59,I44) X(4,36,II49_2) X(4,37,II50_2) X(4,38,II51_2) \
 X(5,35,II48) X(5,36,II49) X(5,37,II50) X(5,38,II51) X(5,39,II52) \
 X(6,38,I49_2) X(6,45,II50_2) X(6,46,II51_2) \
 X(7,47,II46_2) X(7,50,II49_2) X(7,51,II50_2) X(7,52,II51_2) \
 X(0,63,I48|II48) X(0,62,I47|II47) X(0,61,I46|II46) X(0,60,I45|II45) \
 X(1,42,I49_2) X(1,43,I50_2) X(2,36,I50) X(2,37,I51) X(2,38,I52) X(3,48,I51|I52) X(4,37,I51_2) X(5,57,II55) \
 X(0,63,0) X(0,63,0) X(0,63,0) X(0,63,0)

#define X(s, i, m) (s) | (63 - (i)) << 3,
static const uint8_t cond_c[160] = { CONDS };
#undef X
#define X(s, i, m) m,
static const uint32_t cond_m[160] __attribute__((aligned(32))) = { CONDS };
#undef X

#define PS(b) ((b) < 4 ? (b) : 0x80 | ((b) < 8 ? (b) - 4 : (b) - 24))
static const uint8_t gbuild[3][32] = {
    { PS(29), PS(4), PS(4), PS(6), PS(6), PS(1), PS(3), PS(2),
      PS(29), PS(29), PS(29), PS(1), PS(6), PS(6), PS(28), PS(7),
      1, 3, 4, 1, 2, 1, 4, 1,
      0, 0, 0, 0, 0, 0xFF, 0, 0xFF },
    { PS(29), PS(5), PS(29), PS(4), PS(0), PS(30), PS(1), PS(1),
      PS(29), PS(30), PS(29), PS(4), PS(30), PS(28), PS(1), PS(1),
      2, 4, 3, 2, 5, 5, 2, 4,
      0xFF, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF },
    { PS(0), PS(1), PS(4), PS(29), PS(1), PS(4), 0, 0,
      PS(5), PS(1), PS(4), PS(29), PS(6), PS(29), 0, 0,
      1, 8, 1, 7, 0, 2, 0, 0,
      0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0 },
};

static inline uint32_t rol(uint32_t x, int n) { return x << n | x >> (32 - n); }

__attribute__((target("avx2")))
static inline __m128i rolv(__m128i x, __m128i n)
{
    return _mm_or_si128(_mm_sllv_epi32(x, n), _mm_srlv_epi32(x, _mm_sub_epi32(_mm_set1_epi32(32), n)));
}

__attribute__((target("avx2")))
static inline __m256i load8u(const uint8_t *p) { return _mm256_cvtepu8_epi32(_mm_loadl_epi64((const __m128i *)p)); }
__attribute__((target("avx2")))
static inline __m256i load8s(const uint8_t *p) { return _mm256_cvtepi8_epi32(_mm_loadl_epi64((const __m128i *)p)); }
__attribute__((target("avx2")))
static inline __m256i pair(__m128i lo, __m128i hi) { return _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1); }

/* The round goes first so the chain through ihv starts early; the schedule runs four groups ahead in registers. */
#define PH(f, lo, hi) \
    for (int g = lo; g < hi; ++g) { \
        __m128i e_ = _mm_sha1nexte_epu32(prev, w0); \
        prev = abcd; \
        abcd = _mm_sha1rnds4_epu32(abcd, e_, f); \
        if (g < 16) { \
            __m128i n = _mm_sha1msg2_epu32(_mm_xor_si128(_mm_sha1msg1_epu32(w0, w1), w2), w3); \
            _mm_storeu_si128((__m128i *)ctx->m1 + g + 4, _mm_shuffle_epi32(n, 0x1B)); \
            w0 = w1; w1 = w2; w2 = w3; w3 = n; \
        } else { \
            w0 = w1; w1 = w2; w2 = w3; \
        } \
    }

#define LD(i) _mm_loadu_si128((const __m128i *)(ctx->m1 + (i)))

__attribute__((target("sse4.1,avx2,sha,gfni")))
void kinship_new(SHA1_CTX *ctx, const uint32_t block[16])
{
    int dc = ctx->detect_coll;
    if (dc && !ctx->ubc_check) {
        kinship_old(ctx, block);
        return;
    }

    const __m128i rev = _mm_set_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    __m128i w0 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 0), rev);
    __m128i w1 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 1), rev);
    __m128i w2 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 2), rev);
    __m128i w3 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 3), rev);

    uint32_t *ihv = ctx->ihv;
    uint32_t h4 = ihv[4];
    __m128i ihv0 = _mm_loadu_si128((const __m128i *)ihv);
    __m128i abcd = _mm_shuffle_epi32(ihv0, 0x1B);
    __m128i abcd0 = abcd;
    /* sha1nexte adds rol30 of lane 3, so rol2(e) makes the first group uniform. */
    __m128i prev = _mm_set_epi32((int)rol(h4, 2), 0, 0, 0);

    _mm_storeu_si128((__m128i *)ctx->m1 + 0, _mm_shuffle_epi32(w0, 0x1B));
    _mm_storeu_si128((__m128i *)ctx->m1 + 1, _mm_shuffle_epi32(w1, 0x1B));
    _mm_storeu_si128((__m128i *)ctx->m1 + 2, _mm_shuffle_epi32(w2, 0x1B));
    _mm_storeu_si128((__m128i *)ctx->m1 + 3, _mm_shuffle_epi32(w3, 0x1B));

    PH(0, 0, 5)
    PH(1, 5, 10)
    PH(2, 10, 14)
    __m128i s56 = abcd;
    PH(2, 14, 15)
    __m128i s60 = abcd;
    PH(3, 15, 16)
    __m128i s64 = abcd;
    PH(3, 16, 17)
    __m128i s68 = abcd;
    PH(3, 17, 20)
    __m128i e = _mm_sha1nexte_epu32(prev, _mm_set_epi32((int)h4, 0, 0, 0));
    abcd = _mm_add_epi32(abcd, abcd0);

    /* Store ihv now so the next block need not wait for ubc_check; a fallback puts the old value back. */
    _mm_storeu_si128((__m128i *)ctx->ihv1, ihv0);
    ctx->ihv1[4] = h4;
    _mm_storeu_si128((__m128i *)ihv, _mm_shuffle_epi32(abcd, 0x1B));
    ihv[4] = (uint32_t)_mm_extract_epi32(e, 3);

    /* The a of steps 56, 57 and 64 come back out of d and c four steps later, as rol30 of themselves. */
    __m128i st58 = rolv(_mm_castps_si128(_mm_shuffle_ps(_mm_castsi128_ps(s56), _mm_castsi128_ps(s60), 0x16)),
                        _mm_setr_epi32(30, 0, 2, 2));
    _mm_storeu_si128((__m128i *)ctx->states[58], st58);
    ctx->states[58][4] = rol((uint32_t)_mm_extract_epi32(s56, 3), 30);
    __m128i st65 = rolv(_mm_blend_epi32(s68, _mm_shuffle_epi32(s64, 0x6C), 0xE), _mm_setr_epi32(2, 0, 30, 0));
    _mm_storeu_si128((__m128i *)ctx->states[65], st65);
    ctx->states[65][4] = (uint32_t)_mm_cvtsi128_si32(s64);

    if (dc) {
        /* Bit planes: dword b of pl/ph holds bit b (or 24 + b) of W[32 + k] at bit k, W[64] at bit 0.
           The words come from m1 in natural order, so the byte shuffle also undoes the lane reversal. */
        const __m256i shA = _mm256_setr_epi8(12, 8, 4, 0, 15, 11, 7, 3, -1, -1, -1, -1, -1, -1, -1, -1,
                                             12, 8, 4, 0, 15, 11, 7, 3, -1, -1, -1, -1, -1, -1, -1, -1);
        const __m256i shB = _mm256_shuffle_epi32(shA, 0x4E);
        const __m256i pidx = _mm256_setr_epi32(4, 0, 6, 2, 5, 1, 7, 3);
        const __m256i gx = _mm256_set1_epi64x(0x8040201008040201LL);
        __m256i t[2];
        for (int p = 0; p < 2; ++p) {
            __m256i ya = pair(p ? LD(48) : _mm_blend_epi32(LD(32), LD(64), 1), LD(36 + 16 * p));
            __m256i yb = pair(LD(40 + 16 * p), LD(44 + 16 * p));
            __m256i s = _mm256_or_si256(_mm256_shuffle_epi8(ya, shA), _mm256_shuffle_epi8(yb, shB));
            t[p] = _mm256_gf2p8affine_epi64_epi8(gx, _mm256_permutevar8x32_epi32(s, pidx), 0);
        }
        __m256i lo = _mm256_unpacklo_epi8(t[0], t[1]), hi = _mm256_unpackhi_epi8(t[0], t[1]);
        __m256i pl = _mm256_unpacklo_epi8(lo, hi), ph = _mm256_unpackhi_epi8(lo, hi);

        __m256i kill = _mm256_setzero_si256();
        const uint8_t *cp = cond_c;
        const uint32_t *mp = cond_m;
#pragma GCC unroll 1
        for (int r = 0; r < 3; ++r) {
            const uint8_t *q = gbuild[r];
            __m256i ia = load8s(q), ib = load8s(q + 8), d = load8u(q + 16), nm = load8s(q + 24);
            __m256i a = _mm256_blendv_epi8(_mm256_permutevar8x32_epi32(pl, ia), _mm256_permutevar8x32_epi32(ph, ia), ia);
            __m256i b = _mm256_blendv_epi8(_mm256_permutevar8x32_epi32(pl, ib), _mm256_permutevar8x32_epi32(ph, ib), ib);
            __m256i rot = _mm256_xor_si256(_mm256_srlv_epi32(b, d),
                                           _mm256_sllv_epi32(b, _mm256_sub_epi32(_mm256_set1_epi32(32), d)));
            __m256i gp = _mm256_xor_si256(_mm256_xor_si256(a, nm), rot);
#pragma GCC unroll 1
            for (int k = r == 0 ? 13 : r == 1 ? 5 : 2; k; --k, cp += 8, mp += 8) {
                __m256i c = load8u(cp);
                __m256i v = _mm256_sllv_epi32(_mm256_permutevar8x32_epi32(gp, c), _mm256_srli_epi32(c, 3));
                kill = _mm256_or_si256(kill, _mm256_and_si256(_mm256_srai_epi32(v, 31),
                                                              _mm256_load_si256((const __m256i *)mp)));
            }
        }
        __m128i r = _mm_or_si128(_mm256_castsi256_si128(kill), _mm256_extracti128_si256(kill, 1));
        r = _mm_or_si128(r, _mm_shuffle_epi32(r, 0x4E));
        r = _mm_or_si128(r, _mm_shuffle_epi32(r, 0xB1));
        if (__builtin_expect(_mm_cvtsi128_si32(r) != -1, 0)) {
            _mm_storeu_si128((__m128i *)ihv, ihv0);
            ihv[4] = h4;
            kinship_old(ctx, block);
            return;
        }
    }
}
