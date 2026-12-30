/* Based on adler32_z of zlib 1.3.1, (C) 1995-2024 Mark Adler, zlib licence. Shortened, with the same behaviour. */
#include <stddef.h>
#include <stdint.h>

#define BASE 65521U
#define NMAX 5552

unsigned long adler32_z(unsigned long adler, const unsigned char *buf, size_t len) {
    unsigned long sum2 = (adler >> 16) & 0xffff;
    adler &= 0xffff;

    if (len == 1) {
        adler += buf[0];
        if (adler >= BASE) adler -= BASE;
        sum2 += adler;
        if (sum2 >= BASE) sum2 -= BASE;
        return adler | (sum2 << 16);
    }

    if (buf == NULL) return 1L;

    if (len < 16) {
        while (len--) {
            adler += *buf++;
            sum2 += adler;
        }
        if (adler >= BASE) adler -= BASE;
        sum2 %= BASE;
        return adler | (sum2 << 16);
    }

    while (len >= NMAX) {
        len -= NMAX;
        unsigned n = NMAX / 16;
        do {
            for (int i = 0; i < 16; i++) {
                adler += buf[i];
                sum2 += adler;
            }
            buf += 16;
        } while (--n);
        adler %= BASE;
        sum2 %= BASE;
    }

    if (len) {
        while (len >= 16) {
            len -= 16;
            for (int i = 0; i < 16; i++) {
                adler += buf[i];
                sum2 += adler;
            }
            buf += 16;
        }
        while (len--) {
            adler += *buf++;
            sum2 += adler;
        }
        adler %= BASE;
        sum2 %= BASE;
    }

    return adler | (sum2 << 16);
}
