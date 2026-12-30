/* Compares a version with zlib's longest_match on generated windows: texts with many repeats, all levels, positions
   near both ends of the window, and short lookaheads, which are rare in live calls. A read past the end of the window
   ends the check. */
#define longest_match reference
#include "old.c"
#undef longest_match
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>

unsigned kinship_new(deflate_state *s, unsigned cur_match);
unsigned kinship_old(deflate_state *s, unsigned cur_match) { return reference(s, cur_match); }

static unsigned long long seed = 88172645463325252ull;
static unsigned long long next(void) {
    seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
    return seed;
}

enum { SIZE = 32768, HASH = 32768 };

int main(void) {
    unsigned char *all = mmap(0, 2 * SIZE + 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    unsigned char *window = all + 4096;
    if (all == MAP_FAILED || mprotect(all, 4096, PROT_NONE) || mprotect(window + 2 * SIZE, 4096, PROT_NONE)) return 2;
    static uint16_t prev[SIZE], head[HASH];
    static const unsigned levels[][4] = { { 4, 8, 16, 4 }, { 8, 32, 32, 32 }, { 8, 128, 128, 32 }, { 32, 258, 1024, 258 }, { 32, 258, 4096, 258 } };
    unsigned long calls = 0, found = 0;
    for (time_t end = time(0) + 12; time(0) < end;) {
        /* Words from a small set, so that matches of all lengths occur. */
        unsigned words = 2 + next() % 60, longest = 1 + next() % 40, letters = 1 + next() % 26;
        static unsigned char word[64][64];
        for (unsigned i = 0; i < words; i++) for (unsigned j = 0; j < longest; j++) word[i][j] = 'a' + next() % letters;
        for (unsigned at = 0; at < 2 * SIZE;) {
            unsigned length = 1 + next() % longest, which = next() % words;
            for (unsigned j = 0; j < length && at < 2 * SIZE; j++) window[at++] = word[which][j];
        }
        memset(prev, 0, sizeof prev);
        memset(head, 0, sizeof head);
        for (unsigned at = 0; at + 3 < 2 * SIZE; at++) {
            unsigned hash = ((window[at] << 10) ^ (window[at + 1] << 5) ^ window[at + 2]) & (HASH - 1);
            unsigned chain = head[hash];
            prev[at & (SIZE - 1)] = chain;
            head[hash] = at;
            if (!chain || at - chain > SIZE - 262 || at + 258 > 2 * SIZE || next() % 4) continue;
            const unsigned *level = levels[next() % 5];
            deflate_state old = { 0 }, new;
            old.w_size = SIZE; old.w_mask = SIZE - 1; old.window = window; old.window_size = 2 * SIZE; old.prev = prev;
            old.strstart = at;
            old.match_start = next();
            old.lookahead = next() % 5 ? 2 * SIZE - at : 1 + next() % 300;
            if (old.lookahead > 2 * SIZE - at) old.lookahead = 2 * SIZE - at;
            old.prev_length = next() % 3 ? 2 : 2 + next() % 200;
            old.good_match = level[0]; old.nice_match = level[1]; old.max_chain_length = level[2];
            new = old;
            unsigned a = reference(&old, chain), b = kinship_new(&new, chain);
            calls++;
            found += a > old.prev_length;
            if ((a != b) || memcmp(&old, &new, sizeof old)) {
                printf("wrong result after %lu calls: length %u instead of %u, start %u instead of %u\n", calls, b, a, new.match_start, old.match_start);
                return 1;
            }
        }
    }
    printf("%lu calls equal, %lu of them found a longer match\n", calls, found);
    return calls < 100000;
}
