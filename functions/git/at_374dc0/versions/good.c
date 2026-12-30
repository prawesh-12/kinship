/* SHA-1 with the CPU's SHA instructions, and a quick test whether a block could belong to a known collision attack.
   Only such blocks go to the original, which makes the decision. Written by hand with Claude, based on sha1dc (MIT
   licence, (C) 2017 Marc Stevens and Dan Shumow). NEEDS is generated from the 150 conditions of its ubc_check. */
#include <immintrin.h>
#include <stdint.h>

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

/* An attack is possible only if every pair of bits that it needs has the required value. Each number contains the pairs
   of one attack within one group of 32. */
static const uint32_t NEEDS[4][32] = {
    { 0x0, 0x0, 0x0, 0x0, 0x8220002, 0x0, 0x441004, 0x0, 0x882008, 0x0, 0x4102, 0x0, 0x28204, 0x0, 0x10040408, 0x0, 0x0, 0x0, 0x288804, 0x0, 0x0, 0x0, 0x44020200, 0x0, 0x88040400, 0x0, 0x81800, 0x0, 0x0, 0x0, 0x0, 0x0 },
    { 0x5010000, 0xa020000, 0x4040000, 0x8080001, 0xa000, 0x12, 0x10005000, 0x24, 0x2000a000, 0x49, 0x50004000, 0x10083, 0xa0008000, 0x120006, 0x50000000, 0x24000c, 0x80046, 0x9c, 0x80000000, 0x110028, 0x230041, 0x460083, 0x0, 0x9c0006, 0x0, 0x28001c, 0x0, 0x410838, 0x1830060, 0x20608c0, 0x51c0080, 0xa380010 },
    { 0x5000520, 0xa000a40, 0x50014a0, 0xa102840, 0x0, 0x52051a0, 0x0, 0xa50a240, 0x1, 0x14a05480, 0x2, 0x2850a800, 0x5, 0x51a05000, 0xa, 0xa240a000, 0x11804000, 0x22008100, 0x4, 0x54000200, 0xa8000400, 0x40001800, 0x20000, 0x81002000, 0x40000, 0x2004000, 0x80000, 0x4008000, 0x18000100, 0x20001200, 0x40002500, 0x80004a00 },
    { 0x0, 0x0, 0x10, 0x20, 0x0, 0x0, 0x0, 0x10, 0x0, 0x20, 0x0, 0x40, 0x0, 0x80, 0x800, 0x100000, 0x20, 0x0, 0x0, 0x10, 0x20, 0x40, 0x22020000, 0x80, 0x44040000, 0x100000, 0x88080000, 0x200000, 0x400000, 0x800000, 0x0, 0x0 },
};
#define QUICK \
    GROUP(0, 0xee000eu, \
        _mm256_xor_si256(S(V(34), 30), S(V(35), 25)), \
        _mm256_xor_si256(S(V(56), 29), S(V(57), 24)), \
        _mm256_xor_si256(S(V(39), 25), S(V(40), 30)), \
        _mm256_xor_si256(S(V(47), 25), S(V(48), 30))) \
    GROUP(1, 0xf000800u, \
        S(X(42, 43), 2), \
        S(X(50, 51), 2), \
        S(X(33, 35), 27), \
        S(X(41, 43), 25)) \
    GROUP(2, 0xf000e0u, \
        S(X(46, 48), 25), \
        S(X(43, 45), 2), \
        _mm256_xor_si256(S(V(37), 27), S(V(40), 2)), \
        _mm256_xor_si256(S(V(45), 27), S(V(48), 2))) \
    GROUP(3, 0xe00e0000u, \
        S(X(45, 49), 30), \
        _mm256_xor_si256(S(V(35), 27), S(V(39), 2)), \
        _mm256_xor_si256(S(V(32), 26), S(V(36), 1)), \
        _mm256_xor_si256(S(V(31), 31), S(V(36), 1))) \

#define V(t) _mm256_loadu_si256((const __m256i *)(W + (t)))
#define X(t, u) _mm256_xor_si256(V(t), V(u))
#define S(x, n) _mm256_slli_epi32(x, n)

/* Checks which of 32 pairs do not have the value that an attack needs. Each of a, b, c and d covers eight steps. */
#define GROUP(number, inverted, a, b, c, d)                                                                         \
    {                                                                                                               \
        __m256i ab = _mm256_packs_epi32(_mm256_srai_epi32(a, 31), _mm256_srai_epi32(b, 31));                        \
        __m256i cd = _mm256_packs_epi32(_mm256_srai_epi32(c, 31), _mm256_srai_epi32(d, 31));                        \
        uint32_t wrong = (uint32_t)_mm256_movemask_epi8(_mm256_packs_epi16(ab, cd)) ^ (inverted);                   \
        __m256i all = _mm256_set1_epi32((int)wrong);                                                                \
        for (int i = 0; i < 4; ++i)                                                                                 \
            bad[i] = _mm256_or_si256(bad[i], _mm256_and_si256(all, _mm256_loadu_si256((const __m256i *)NEEDS[number] + i))); \
    }

static inline uint32_t rol(uint32_t x, int n) { return x << n | x >> (32 - n); }

/* Four steps. The words of a vector run from the highest to the lowest. */
#define STEPS(i, w, kind)                                                                                           \
    _mm_storeu_si128((__m128i *)(W + 4 * (i)), _mm_shuffle_epi32(w, 0x1b));                                         \
    e = (i) ? _mm_sha1nexte_epu32(e, w) : _mm_add_epi32(e, w);                                                      \
    before = abcd;                                                                                                  \
    abcd = _mm_sha1rnds4_epu32(abcd, e, kind);                                                                      \
    e = before;
#define EXPAND(a, b, c, d) a = _mm_sha1msg2_epu32(_mm_xor_si128(_mm_sha1msg1_epu32(a, b), c), d);

__attribute__((target("avx2,sha,bmi2"))) void kinship_new(SHA1_CTX *ctx, const uint32_t block[16]) {
    if (ctx->detect_coll && !ctx->ubc_check)
        return kinship_old(ctx, block);
    uint32_t *W = ctx->m1;
    const __m128i turned = _mm_set_epi64x(0x0001020304050607, 0x08090a0b0c0d0e0f);
    __m128i w0 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block), turned);
    __m128i w1 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 1), turned);
    __m128i w2 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 2), turned);
    __m128i w3 = _mm_shuffle_epi8(_mm_loadu_si128((const __m128i *)block + 3), turned);
    const __m128i first = _mm_loadu_si128((const __m128i *)ctx->ihv);
    const uint32_t last = ctx->ihv[4];
    __m128i abcd = _mm_shuffle_epi32(first, 0x1b), e = _mm_insert_epi32(_mm_setzero_si128(), (int)last, 3), before;
    _mm_storeu_si128((__m128i *)ctx->ihv1, first);
    ctx->ihv1[4] = last;

    STEPS(0, w0, 0)
    STEPS(1, w1, 0)
    STEPS(2, w2, 0)
    STEPS(3, w3, 0)
    EXPAND(w0, w1, w2, w3) STEPS(4, w0, 0)
    EXPAND(w1, w2, w3, w0) STEPS(5, w1, 1)
    EXPAND(w2, w3, w0, w1) STEPS(6, w2, 1)
    EXPAND(w3, w0, w1, w2) STEPS(7, w3, 1)
    EXPAND(w0, w1, w2, w3) STEPS(8, w0, 1)
    EXPAND(w1, w2, w3, w0) STEPS(9, w1, 1)
    EXPAND(w2, w3, w0, w1) STEPS(10, w2, 2)
    EXPAND(w3, w0, w1, w2) STEPS(11, w3, 2)
    EXPAND(w0, w1, w2, w3) STEPS(12, w0, 2)
    EXPAND(w1, w2, w3, w0) STEPS(13, w1, 2)
    __m128i at56 = abcd, e56 = e;
    EXPAND(w2, w3, w0, w1) STEPS(14, w2, 2)
    EXPAND(w3, w0, w1, w2) STEPS(15, w3, 3)
    __m128i at64 = abcd, e64 = e;
    EXPAND(w0, w1, w2, w3) STEPS(16, w0, 3)
    EXPAND(w1, w2, w3, w0) STEPS(17, w1, 3)
    EXPAND(w2, w3, w0, w1) STEPS(18, w2, 3)
    EXPAND(w3, w0, w1, w2) STEPS(19, w3, 3)

    /* The states before steps 58 and 65 are not computed directly. They are two steps after 56 and one step after 64. */
    uint32_t a = (uint32_t)_mm_extract_epi32(at56, 3), b = (uint32_t)_mm_extract_epi32(at56, 2);
    uint32_t c = (uint32_t)_mm_extract_epi32(at56, 1), d = (uint32_t)_mm_extract_epi32(at56, 0);
    uint32_t f = rol((uint32_t)_mm_extract_epi32(e56, 3), 30);
    f += rol(a, 5) + ((b & c) | (d & (b | c))) + 0x8F1BBCDC + W[56];
    b = rol(b, 30);
    d += rol(f, 5) + ((a & b) | (c & (a | b))) + 0x8F1BBCDC + W[57];
    a = rol(a, 30);
    /* Here d, f, a, b, c are the variables that SHA-1 calls a, b, c, d, e. */
    uint32_t *state = ctx->states[58];
    state[2] = d, state[3] = f, state[4] = a, state[0] = b, state[1] = c;

    a = (uint32_t)_mm_extract_epi32(at64, 3), b = (uint32_t)_mm_extract_epi32(at64, 2);
    c = (uint32_t)_mm_extract_epi32(at64, 1), d = (uint32_t)_mm_extract_epi32(at64, 0);
    f = rol((uint32_t)_mm_extract_epi32(e64, 3), 30) + rol(a, 5) + (b ^ c ^ d) + 0xCA62C1D6 + W[64];
    state = ctx->states[65];
    state[0] = f, state[1] = a, state[2] = rol(b, 30), state[3] = c, state[4] = d;

    if (ctx->detect_coll) {
        __m256i bad[4] = { _mm256_setzero_si256(), _mm256_setzero_si256(), _mm256_setzero_si256(), _mm256_setzero_si256() };
        QUICK
        const __m256i zero = _mm256_setzero_si256();
        __m256i possible = _mm256_or_si256(
            _mm256_or_si256(_mm256_cmpeq_epi32(bad[0], zero), _mm256_cmpeq_epi32(bad[1], zero)),
            _mm256_or_si256(_mm256_cmpeq_epi32(bad[2], zero), _mm256_cmpeq_epi32(bad[3], zero)));
        if (!_mm256_testz_si256(possible, possible))
            return kinship_old(ctx, block);
    }
    _mm_storeu_si128((__m128i *)ctx->ihv, _mm_add_epi32(first, _mm_shuffle_epi32(abcd, 0x1b)));
    ctx->ihv[4] = last + rol((uint32_t)_mm_extract_epi32(e, 3), 30);
}
