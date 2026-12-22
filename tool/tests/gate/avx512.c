#include <immintrin.h>
#include <stdint.h>

__attribute__((target("avx512f")))
unsigned long kinship_new(const unsigned char *buf) {
    __m512i v = _mm512_loadu_si512((const void *)buf);
    return (unsigned long)_mm_cvtsi128_si64(_mm512_castsi512_si128(v));
}
