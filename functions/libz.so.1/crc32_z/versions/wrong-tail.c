/* Wrong on purpose: CRC-32 that processes 16-byte blocks and ignores the bytes after the last block. */
#include <stddef.h>
#include <stdint.h>

unsigned long kinship_new(unsigned long crc, const unsigned char *buf, unsigned long len) {
    if (buf == NULL) {
        return 0;
    }

    uint32_t c = (uint32_t)crc ^ 0xffffffffU;
    unsigned long aligned = len & ~15UL;
    for (unsigned long i = 0; i < aligned; i++) {
        c ^= buf[i];
        for (int k = 0; k < 8; k++) {
            c = (c >> 1) ^ (0xedb88320U & (uint32_t)-(int32_t)(c & 1));
        }
    }
    return (unsigned long)(c ^ 0xffffffffU);
}
