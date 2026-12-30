/* longest_match of zlib 1.3.1, (C) 1995-2024 Jean-loup Gailly and Mark Adler, zlib licence. Shortened: the state
   contains only the fields that the function uses, at the same offsets as in Ubuntu's build. */
#include <stdint.h>

typedef struct {
    unsigned char unused1[0x50];
    unsigned w_size;            /* 0x50, a power of 2 */
    unsigned w_bits;
    unsigned w_mask;            /* 0x58 */
    unsigned unused2;
    unsigned char *window;      /* 0x60: 2 * w_size bytes, and initialised for at least 258 bytes after the data */
    unsigned long window_size;
    uint16_t *prev;             /* 0x70: w_size entries */
    unsigned char unused3[0xac - 0x78];
    unsigned strstart;          /* 0xac */
    unsigned match_start;       /* 0xb0: the only field that is written */
    unsigned lookahead;         /* 0xb4 */
    unsigned prev_length;       /* 0xb8 */
    unsigned max_chain_length;  /* 0xbc */
    unsigned char unused4[0xcc - 0xc0];
    unsigned good_match;        /* 0xcc */
    int nice_match;             /* 0xd0 */
} deflate_state;

#define MAX_MATCH 258
#define MIN_LOOKAHEAD 262

unsigned longest_match(deflate_state *s, unsigned cur_match) {
    unsigned chain_length = s->max_chain_length;
    unsigned char *scan = s->window + s->strstart;
    int best_len = (int)s->prev_length;
    int nice_match = s->nice_match;
    unsigned limit = s->strstart > s->w_size - MIN_LOOKAHEAD ? s->strstart - (s->w_size - MIN_LOOKAHEAD) : 0;

    if (s->prev_length >= s->good_match)
        chain_length >>= 2;
    if ((unsigned)nice_match > s->lookahead)
        nice_match = (int)s->lookahead;
    do {
        unsigned char *match = s->window + cur_match;
        /* The last two bytes of the best match so far, and the first two bytes, must be equal. */
        if (*(uint16_t *)(match + best_len - 1) != *(uint16_t *)(scan + best_len - 1) ||
            *(uint16_t *)match != *(uint16_t *)scan)
            continue;
        /* The third byte is equal too, because the hash is equal. Bytes after the lookahead are also compared, up to
           MAX_MATCH. */
        int len = 3;
        while (len < MAX_MATCH && scan[len] == match[len])
            len++;
        if (len > best_len) {
            s->match_start = cur_match;
            best_len = len;
            if (len >= nice_match)
                break;
        }
    } while ((cur_match = s->prev[cur_match & s->w_mask]) > limit && --chain_length != 0);

    return (unsigned)best_len <= s->lookahead ? (unsigned)best_len : s->lookahead;
}
