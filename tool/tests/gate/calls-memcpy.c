#include <stddef.h>
#include <stdint.h>

extern void *memcpy(void *dst, const void *src, size_t n);

unsigned long kinship_new(unsigned long a, const unsigned char *buf, unsigned long len) {
    unsigned char tmp[16];
    if (len > 16) len = 16;
    memcpy(tmp, buf, len);
    return a + tmp[0];
}
