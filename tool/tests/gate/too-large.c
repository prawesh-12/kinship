#include <stdint.h>

static const uint8_t BIG[256] = { 1, 2, 3, 4 };

unsigned long kinship_new(unsigned long x) {
    return BIG[x & 255];
}
