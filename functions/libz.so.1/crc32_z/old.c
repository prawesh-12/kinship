/* Based on crc32_z of zlib 1.3.1, (C) 1995-2024 Mark Adler, zlib licence. Shortened, with the same behaviour, and
   without its tables. */
#include <stddef.h>
#include <stdint.h>

/* The standard reflected CRC-32 polynomial is 0xEDB88320. The original uses lookup tables for it. */
unsigned long crc32_z(unsigned long crc, const unsigned char *buf, size_t len) {
    if (buf == NULL) {
        return 0;
    }

    uint32_t c = (uint32_t)crc ^ 0xffffffffU;
    while (len--) {
        c ^= *buf++;
        for (int k = 0; k < 8; k++) {
            c = (c >> 1) ^ (0xedb88320U & (uint32_t)-(int32_t)(c & 1));
        }
    }
    return (unsigned long)(c ^ 0xffffffffU);
}
