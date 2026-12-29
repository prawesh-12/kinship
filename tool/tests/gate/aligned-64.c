#include <stdint.h>

static const uint8_t __attribute__((aligned(64))) TABLE[32] = {
    1, 2, 3, 4, 5, 6, 7, 8,
    9, 10, 11, 12, 13, 14, 15, 16,
    17, 18, 19, 20, 21, 22, 23, 24,
    25, 26, 27, 28, 29, 30, 31, 32,
};

unsigned long kinship_new(unsigned long x) {
    return TABLE[x & 31];
}
