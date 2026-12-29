#include <stdint.h>
#include <stddef.h>
#include <immintrin.h>

typedef struct {
    unsigned char unused1[0x50];
    unsigned w_size;
    unsigned w_bits;
    unsigned w_mask;
    unsigned unused2;
    unsigned char *window;
    unsigned long window_size;
    uint16_t *prev;
    unsigned char unused3[0xac - 0x78];
    unsigned strstart;
    unsigned match_start;
    unsigned lookahead;
    unsigned prev_length;
    unsigned max_chain_length;
    unsigned char unused4[0xcc - 0xc0];
    unsigned good_match;
    int nice_match;
} deflate_state;

#define MAX_MATCH 258
#define MIN_LOOKAHEAD 262

typedef uint16_t unaligned_u16 __attribute__((aligned(1), may_alias));

extern unsigned kinship_old(deflate_state *s, unsigned cur_match);

__attribute__((target("avx2,bmi,bmi2")))
unsigned kinship_new(deflate_state *s, unsigned cur_match) {
    unsigned strstart = s->strstart;
    unsigned w_size = s->w_size;

    /* The 16-byte loads need MAX_MATCH bytes of window behind both positions. */
    if (__builtin_expect(strstart > 2 * w_size - MAX_MATCH || cur_match > strstart, 0))
        return kinship_old(s, cur_match);

    const unsigned char *window = s->window;
    const unsigned char *scan = window + strstart;
    int best_len = (int)s->prev_length;
    const unsigned char *window_end = window + best_len - 1;
    uint16_t scan_end = *(const unaligned_u16 *)(scan + best_len - 1);

    const uint16_t *prev = s->prev;
    unsigned w_mask = s->w_mask;
    unsigned max_distance = w_size - MIN_LOOKAHEAD;
    unsigned limit = strstart > max_distance ? strstart - max_distance : 0;
    unsigned chain_length = s->max_chain_length;
    chain_length = (unsigned)best_len >= s->good_match ? chain_length >> 2 : chain_length;

    for (;;) {
        if (__builtin_expect(*(const unaligned_u16 *)(window_end + cur_match) == scan_end, 0)) {
            const unsigned char *match = window + cur_match;
            if (__builtin_expect(*(const unaligned_u16 *)match == *(const unaligned_u16 *)scan, 1)) {
                /* Starting at 2, sixteen vectors end exactly at MAX_MATCH.
                   Bit 0 is byte 2, which the original takes as equal. */
                int len = 2;
                unsigned equal = 1;
                for (;;) {
                    __m128i scan_bytes = _mm_loadu_si128((const __m128i *)(scan + len));
                    __m128i match_bytes = _mm_loadu_si128((const __m128i *)(match + len));
                    equal |= (unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(scan_bytes, match_bytes));
                    if (__builtin_expect(equal != 0xffffu, 1)) {
                        len += __builtin_ctz(~equal);
                        break;
                    }
                    len += 16;
                    if (len == MAX_MATCH)
                        break;
                    equal = 0;
                }
                if (len > best_len) {
                    unsigned nice_match = (unsigned)s->nice_match;
                    unsigned lookahead = s->lookahead;
                    nice_match = nice_match > lookahead ? lookahead : nice_match;
                    s->match_start = cur_match;
                    best_len = len;
                    if (len >= (int)nice_match)
                        break;
                    window_end = window + len - 1;
                    scan_end = *(const unaligned_u16 *)(scan + len - 1);
                }
            }
        }
        cur_match = prev[cur_match & w_mask];
        if (cur_match <= limit || --chain_length == 0)
            break;
    }

    unsigned lookahead = s->lookahead;
    return (unsigned)best_len <= lookahead ? (unsigned)best_len : lookahead;
}
