/* Compares a version with zlib's inflate_fast on random input with random codes: every length and distance, a window
   that is full or not, errors, and every way to stop. The input, the output, and the window each end at a page that
   cannot be accessed. */
#define inflate_fast reference
#include "old.c"
#undef inflate_fast
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>

#define ZLIB_INTERNAL
#define FAR
#define MAXBITS 15
#define ENOUGH_LENS 852
#define ENOUGH_DISTS 592
typedef enum { CODES, LENS, DISTS } codetype;
#include "reference/inftrees.c"

void kinship_new(z_stream *strm, unsigned start);
void kinship_old(z_stream *strm, unsigned start) { reference(strm, start); }

static unsigned long long seed = 88172645463325252ull;
static unsigned long long next(void) {
    seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
    return seed;
}

enum { PAGE = 4096, ROOM = 40 * PAGE, WINDOW = 32768 };

/* Returns `size` bytes that are followed by a page that cannot be accessed. */
static unsigned char *before_a_wall(size_t size) {
    unsigned char *all = mmap(0, size + PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (all == MAP_FAILED || mprotect(all + size, PAGE, PROT_NONE)) exit(2);
    return all;
}

/* Creates the lengths of a complete code for `symbols` symbols, of which `used` occur. */
static void random_code(unsigned short *lens, unsigned symbols, unsigned used) {
    unsigned char made[320] = { 1, 1 };
    unsigned count = 2;
    while (count < used) {
        unsigned which = next() % count;
        /* Sometimes splits the longest code, so that 15-bit codes and second tables occur. */
        if (next() % 4 == 0) for (unsigned i = 0; i < count; i++) if (made[i] > made[which] && made[i] < MAXBITS) which = i;
        if (made[which] == MAXBITS) continue;
        made[count++] = ++made[which];
    }
    memset(lens, 0, symbols * sizeof *lens);
    for (unsigned i = 0; i < count; i++) {
        unsigned at = next() % symbols;
        while (lens[at]) at = (at + 1) % symbols;
        lens[at] = made[i];
    }
}

int main(void) {
    static struct inflate_state state, old_state, new_state;
    static unsigned char seen_window[WINDOW];
    static code tables[2][ENOUGH_LENS + ENOUGH_DISTS];
    static unsigned char *out[2];
    unsigned char *input = before_a_wall(2 * PAGE), *text = malloc(ROOM), *ring = before_a_wall(WINDOW);
    out[0] = before_a_wall(ROOM);
    out[1] = before_a_wall(ROOM);
    for (unsigned i = 0; i < ROOM; i++) text[i] = next();
    for (unsigned i = 0; i < WINDOW; i++) seen_window[i] = ring[i] = next();
    unsigned long calls = 0, bytes = 0, ends[3] = { 0 };
    for (time_t end = time(0) + 12; time(0) < end;) {
        unsigned short lens[320], work[288];
        code *lcode = tables[0], *dcode, *free = tables[0];
        unsigned lbits = 9 + next() % 2, dbits = 6 + next() % 4;
        /* Symbols 286 and 287 and distances 30 and 31 are errors. */
        unsigned with_errors = next() % 4 == 0 ? 2 : 0;
        random_code(lens, 286 + with_errors, 2 + next() % 285);
        /* The end-of-block symbol always exists and is usually rare. */
        if (!lens[256]) for (unsigned i = 0; i < 286; i++) if (lens[i] && (lens[i] > 9 || i > 200)) { lens[256] = lens[i]; lens[i] = 0; break; }
        if (inflate_table(LENS, lens, 286 + with_errors, &free, &lbits, work)) continue;
        dcode = free;
        random_code(lens, 30 + with_errors, 2 + next() % 29);
        /* Some codes use mostly short distances, so that copies overlap. */
        if (next() % 3 == 0) {
            memset(lens, 0, sizeof lens);
            for (unsigned i = 0; i < 8; i++) lens[i] = 3;
        }
        if (inflate_table(DISTS, lens, 30 + with_errors, &free, &dbits, work)) continue;
        for (unsigned turn = 0; turn < 20; turn++) {
            unsigned have = 6 + next() % (next() % 2 ? 60 : 2 * PAGE - 6), room = 258 + next() % (next() % 2 ? 400 : ROOM - WINDOW - 258);
            unsigned written = next() % 3 ? next() % WINDOW : 0;
            unsigned char *in = input + 2 * PAGE - have;
            for (unsigned i = 0; i < have; i++) in[i] = next() >> 11;
            memset(&state, 0, sizeof state);
            state.mode = LEN;
            state.wsize = next() % 4 ? WINDOW : next() % 2 ? 0 : 1u << (9 + next() % 7);
            state.whave = state.wsize && next() % 4 == 0 ? next() % (state.wsize + 1) : state.wsize;
            state.wnext = state.whave < state.wsize ? state.whave : next() % 2 && state.wsize ? next() % state.wsize : 0;
            state.window = ring + WINDOW - state.wsize;
            state.bits = next() % 8;
            state.hold = next() & ((1u << state.bits) - 1);
            state.lencode = lcode;
            state.distcode = dcode;
            state.lenbits = lbits;
            state.distbits = dbits;
            state.sane = 1;
            z_stream stream[2];
            struct inflate_state *states[2] = { &old_state, &new_state };
            unsigned at = ROOM - room - written;
            for (unsigned i = 0; i < 2; i++) {
                *states[i] = state;
                memcpy(out[i] + at, text + at, room + written);
                stream[i] = (z_stream){ .next_in = in, .avail_in = have, .next_out = out[i] + at + written, .avail_out = room, .state = states[i] };
            }
            reference(&stream[0], room + written);
            kinship_new(&stream[1], room + written);
            calls++;
            bytes += room - stream[0].avail_out;
            ends[old_state.mode == LEN ? 0 : old_state.mode == TYPE ? 1 : 2]++;
            const char *what = stream[0].next_in != stream[1].next_in || stream[0].avail_in != stream[1].avail_in ? "where the input stops"
                : stream[0].avail_out != stream[1].avail_out || stream[0].next_out - out[0] != stream[1].next_out - out[1] ? "where the output stops"
                : stream[0].msg != stream[1].msg ? "the message"
                : memcmp(&old_state, &new_state, sizeof state) ? "the state"
                : memcmp(out[0] + at, out[1] + at, room + written) ? "the output"
                : memcmp(ring, seen_window, WINDOW) ? "the window" : 0;
            if (what) {
                printf("wrong result after %lu calls, with %u bytes of input and space for %u bytes of output: %s\n", calls, have, room, what);
                return 1;
            }
        }
    }
    printf("%lu calls equal, %lu bytes written. Calls that stopped at the end of a buffer: %lu, at the end of a block: %lu, with an error: %lu\n",
           calls, bytes, ends[0], ends[1], ends[2]);
    return calls < 10000 || !ends[0] || !ends[1] || !ends[2];
}
