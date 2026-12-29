#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

struct inflate_state {
    void *strm;
    int mode;                   /* 8 */
    unsigned char unused1[60 - 12];
    unsigned wsize;             /* 60 */
    unsigned whave;
    unsigned wnext;
    unsigned char *window;      /* 72 */
    unsigned long hold;         /* 80 */
    unsigned bits;              /* 88 */
    unsigned char unused2[104 - 92];
    const void *lencode;        /* 104 */
    const void *distcode;       /* 112 */
    unsigned lenbits;           /* 120 */
    unsigned distbits;          /* 124 */
};

typedef struct {
    const unsigned char *next_in;
    unsigned avail_in;          /* 8 */
    unsigned long total_in;
    unsigned char *next_out;    /* 24 */
    unsigned avail_out;         /* 32 */
    unsigned long total_out;
    const char *msg;            /* 48 */
    struct inflate_state *state;/* 56 */
} z_stream;

extern void kinship_old(z_stream *strm, unsigned start);

typedef uint32_t __attribute__((may_alias)) entry;  /* op, bits, val from the low end */
typedef uint64_t __attribute__((may_alias, aligned(1))) word;

static const uint8_t iota[16] __attribute__((aligned(16))) =
    {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15};

#define TYPE 16191
/* Room kept at the top of the loop: two literals, then 258 rounded up to 272. */
#define ROOM 274
/* Input kept after a fill: two more fills, and 6 bytes left for the original. */
#define INPUT 16

#define TAKE(n) do { unsigned n_ = (n); hold >>= n_; bits -= n_; ob -= (int)n_; } while (0)
#define CODE_BITS ((uint8_t)(e >> 8))
/* The original's fetches, on its bit count only. */
#define NEED15 (ob += ((ob - 15) >> 31) & 16)
#define OWED8 (ob += (ob >> 31) & 8)
#define FILL do { hold |= *(const word *)in << bits; \
                  in += (63 - bits) >> 3; bits |= 56; } while (0)
#define LITERAL do { NEED15; TAKE(CODE_BITS); \
                     *out++ = (unsigned char)(e >> 16); } while (0)
/* Keeps gcc from unrolling or vectorizing a loop. */
#define OPAQUE(x) __asm__("" : "+r"(x))

__attribute__((target("avx2,bmi,bmi2")))
void kinship_new(z_stream *strm, unsigned start)
{
    struct inflate_state *state = strm->state;
    uint64_t hold = state->hold;
    unsigned bits = state->bits;

    if (strm->avail_in < INPUT || (hold >> bits))
        goto old;

    const unsigned char *in = strm->next_in;
    const unsigned char *lim = in + strm->avail_in - INPUT;
    unsigned char *out = strm->next_out;
    unsigned char *beg = out - (start - strm->avail_out);
    unsigned char *olim = out + strm->avail_out - ROOM;
    const entry *lcode = (const entry *)state->lencode;
    const entry *dcode = (const entry *)state->distcode;
    unsigned lenbits = state->lenbits;
    unsigned distbits = state->distbits;
    int ob = (int)bits;         /* the bit count the original would have */

    for (;;) {
        uint32_t e;
        unsigned len, dist, op, extra;
        const unsigned char *from;
        __m128i v;

        FILL;
        if (in > lim || out > olim)
            break;

        e = lcode[_bzhi_u64(hold, lenbits)];
        if (!(uint8_t)e) {
            LITERAL;
            e = lcode[_bzhi_u64(hold, lenbits)];
            if (!(uint8_t)e) {
                LITERAL;
                e = lcode[_bzhi_u64(hold, lenbits)];
            }
        }

        NEED15;
        for (;;) {
            TAKE(CODE_BITS);
            if (e & 16)
                break;
            if (!(uint8_t)e) {
                *out++ = (unsigned char)(e >> 16);
                goto next;
            }
            if (e & 64) {
                if (!(e & 32))
                    goto old;
                state->mode = TYPE;
                goto finish;
            }
            e = lcode[(e >> 16) + _bzhi_u32((uint32_t)hold, e)];
        }
        extra = e & 15;
        len = (e >> 16) + _bzhi_u32((uint32_t)hold, extra);
        TAKE(extra);
        OWED8;

        NEED15;
        FILL;
        e = dcode[_bzhi_u64(hold, distbits)];
        for (;;) {
            TAKE(CODE_BITS);
            if (e & 16)
                break;
            if (e & 64)
                goto old;
            e = dcode[(e >> 16) + _bzhi_u32((uint32_t)hold, e)];
        }
        extra = e & 15;
        dist = (e >> 16) + _bzhi_u32((uint32_t)hold, extra);
        TAKE(extra);
        OWED8;
        OWED8;

        from = out - dist;
        op = (unsigned)(out - beg);
        if (dist > op) {
            const unsigned char *window = state->window;
            const unsigned char *wend = window + state->wsize;
            unsigned wnext = state->wnext;

            op = dist - op;
            if (op > state->whave)
                goto old;
            from = (op > wnext ? wend : window) +
                   ((ptrdiff_t)wnext - (ptrdiff_t)op);
            if (op < len || wend - from < (ptrdiff_t)len + 16) {
                do {
                    if (from == wend)
                        from = window;
                    *out++ = *from++;
                    OPAQUE(len);
                } while (--len && --op);
                if (!len)
                    goto next;
                from = out - dist;
            }
        }

        v = _mm_loadu_si128((const __m128i *)from);
        if (dist < 16) {
            /* x = iota mod dist: a subtraction that wraps loses the min */
            __m128i x = _mm_load_si128((const __m128i *)iota);
            __m128i d = _mm_set1_epi8((char)(dist << 3));
            unsigned steps = 4;
            do {
                x = _mm_min_epu8(x, _mm_sub_epi8(x, d));
                d = _mm_srli_epi16(d, 1);
                OPAQUE(steps);
            } while (--steps);
            v = _mm_shuffle_epi8(v, x);
            /* in phase again, and at least 16 behind, after one chunk */
            from += (ptrdiff_t)_mm_extract_epi8(x, 15) - 15;
        }
        while (len > 16) {
            _mm_storeu_si128((__m128i *)out, v);
            out += 16;
            from += 16;
            len -= 16;
            v = _mm_loadu_si128((const __m128i *)from);
        }
        {
            __m128i keep = _mm_loadu_si128((const __m128i *)out);
            __m128i mask = _mm_cmpgt_epi8(_mm_set1_epi8((char)len),
                               _mm_load_si128((const __m128i *)iota));
            _mm_storeu_si128((__m128i *)out, _mm_blendv_epi8(keep, v, mask));
            out += len;
        }
    next:;
    }

finish:;
    /* The original stops by itself below 258 bytes of room. */
    int ended = state->mode == TYPE || out > olim + (ROOM - 258);
    if (ended)
        ob &= 7;                /* ob and bits agree modulo 8 */
    in -= (bits - (unsigned)ob) >> 3;
    strm->next_in = in;
    strm->next_out = out;
    strm->avail_in = (unsigned)(lim + INPUT - in);
    strm->avail_out = (unsigned)(olim + ROOM - out);
    state->hold = _bzhi_u64(hold, (unsigned)ob);
    state->bits = (unsigned)ob;
    if (ended)
        return;

old:
    /* Errors come here with strm untouched, so the original redoes the call. */
    kinship_old(strm, start);
}
