#include <stdint.h>

static const uint8_t TABLE[16] = {
    16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1
};

unsigned long kinship_new(unsigned long x) {
    return TABLE[x & 15];
}
