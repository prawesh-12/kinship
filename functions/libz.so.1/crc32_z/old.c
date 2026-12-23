/* zlib license: (C) 1995-2024 Mark Adler (reference crc32_z from zlib 1.3.1, table omitted). */
#include <stddef.h>
#include <stdint.h>

/* Standard reflected CRC-32 polynomial: 0xEDB88320.
 * Table of the usual 256-entry CRC-32 is used by the original. */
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
