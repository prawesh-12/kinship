/* Wrong on purpose: it counts one byte too few for long distances, so it sometimes stops one symbol late. */
#include <immintrin.h>
#include <stdint.h>

typedef struct { uint8_t op, bits; uint16_t val; } code;

struct inflate_state {
    void *strm;
    int mode;
    uint8_t unused1[60 - 12];
    unsigned wsize, whave, wnext;
    uint8_t *window;
    uint64_t hold;
    unsigned bits;
    uint8_t unused2[104 - 92];
    const code *lencode, *distcode;
    unsigned lenbits, distbits;
};

typedef struct {
    const uint8_t *next_in;
    unsigned avail_in;
    uint64_t total_in;
    uint8_t *next_out;
    unsigned avail_out;
    uint64_t total_out;
    const char *msg;
    struct inflate_state *state;
} z_stream;

extern void kinship_old(z_stream *strm, unsigned start);

typedef uint64_t __attribute__((aligned(1), may_alias)) any64;
typedef uint32_t __attribute__((aligned(1), may_alias)) any32;

/* Copies exactly `len` >= 1 bytes from `far` bytes back. */
__attribute__((target("sse4.1"))) static inline uint8_t *copied(uint8_t *out, const uint8_t *from, unsigned len, uint64_t far) {
    uint8_t *end = out + len;
    if (__builtin_expect(far >= 16, 1)) {
        if (len > 16) {
            do { _mm_storeu_si128((void *)out, _mm_loadu_si128((const void *)from)); out += 16; from += 16; } while (out < end - 16);
            from -= out - (end - 16);
            _mm_storeu_si128((void *)(end - 16), _mm_loadu_si128((const void *)from));
        } else {
            /* Bytes after the end of the copy keep their values. There is always space, because at least 258 bytes are
               free at each symbol. */
            const __m128i up = _mm_setr_epi8(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15);
            __m128i inside = _mm_cmpgt_epi8(_mm_set1_epi8(len), up);
            _mm_storeu_si128((void *)out, _mm_blendv_epi8(_mm_loadu_si128((const void *)out), _mm_loadu_si128((const void *)from), inside));
        }
        return end;
    }
    if (far >= 8) while (end - out >= 8) { *(any64 *)out = *(const any64 *)from; out += 8; from += 8; }
    while (out != end) { *out = *from++; __asm__("" : "+r"(out)); out++; }
    return end;
}

__attribute__((target("bmi2,avx2"))) void kinship_new(z_stream *strm, unsigned start) {
    struct inflate_state *state = strm->state;
    const uint8_t *in = strm->next_in, *in_end = in + strm->avail_in;
    uint8_t *out = strm->next_out, *out_end = out + strm->avail_out, *beg = out_end - start;
    const code *lcode = state->lencode, *dcode = state->distcode;
    unsigned lbits = state->lenbits, dbits = state->distbits;
    uint64_t hold = state->hold;
    /* `bits` is the number of bits held here. `had` is the number that the original would hold, which decides where it
       stops. */
    int64_t bits = state->bits, had = bits;

    for (;;) {
        if (__builtin_expect(in_end - in < 8, 0)) {
            in -= (bits - had) >> 3;
            if (in_end - in > 5) goto hand_over;
            in += (bits - had) >> 3;
            goto done;
        }
        hold |= *(const any64 *)in << bits;
        in += (63 - bits) >> 3;
        bits |= 56;

        uint64_t held = hold;
        int64_t before = bits, had_before = had;
        had += had < 15 ? 16 : 0;
        code here = lcode[_bzhi_u64(hold, lbits)];
    length_code:
        hold >>= here.bits;
        bits -= here.bits;
        had -= here.bits;
        if (here.op == 0) {
            *out++ = here.val;
        } else if (here.op & 16) {
            unsigned extra = here.op & 15;
            unsigned len = here.val + _bzhi_u64(hold, extra);
            hold >>= extra;
            bits -= extra;
            had += (had < extra ? 8 : 0) - (int64_t)extra;
            had += had < 15 ? 16 : 0;
            here = dcode[_bzhi_u64(hold, dbits)];
            if (__builtin_expect(!(here.op & 16), 0)) {
                if (here.op & 64) goto roll_back;
                hold >>= here.bits;
                bits -= here.bits;
                had -= here.bits;
                here = dcode[here.val + _bzhi_u64(hold, here.op)];
                if (!(here.op & 16)) goto roll_back;
            }
            hold >>= here.bits;
            bits -= here.bits;
            had -= here.bits;
            extra = here.op & 15;
            uint64_t far = here.val + _bzhi_u64(hold, extra), back = out - beg;
            hold >>= extra;
            bits -= extra;
            had += (had < extra ? 8 : 0) - (int64_t)extra;
            const uint8_t *from = out - far;
            if (__builtin_expect(far > back, 0)) {
                unsigned left = far - back, at = state->wnext, size = state->wsize;
                if (left > state->whave) goto roll_back;
                at = at >= left ? at - left : at + size - left;
                from = state->window + at;
                if (left < len || size - at < len + 16) {
                    do {
                        *out++ = state->window[at];
                        if (++at == size) at = 0;
                    } while (--len && --left);
                    if (!len) goto next;
                    from = out - far;
                    /* Fewer than 16 bytes of space may be left, so copy one byte at a time. */
                    far = 1;
                } else {
                    far = 16;
                }
            }
            out = copied(out, from, len, far);
        } else if (!(here.op & 64)) {
            here = lcode[here.val + _bzhi_u64(hold, here.op)];
            goto length_code;
        } else if (here.op & 32) {
            state->mode = 16191;
            goto done;
        } else {
        roll_back:
            /* An invalid code. The original reads it again and reports the error. */
            hold = held;
            in -= (before - had_before) >> 3;
            had = had_before;
            goto hand_over;
        }
    next:
        if (out_end - out <= 257) goto done;
    }

hand_over:
    strm->next_in = in;
    strm->next_out = out;
    strm->avail_in = in_end - in;
    strm->avail_out = out_end - out;
    state->hold = _bzhi_u64(hold, had);
    state->bits = had;
    kinship_old(strm, start);
    return;

done:
    in -= bits >> 3;
    strm->next_in = in;
    strm->next_out = out;
    strm->avail_in = in_end - in;
    strm->avail_out = out_end - out;
    state->hold = _bzhi_u64(hold, bits & 7);
    state->bits = bits & 7;
}
