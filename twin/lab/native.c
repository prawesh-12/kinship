/* Speed of adler32_z alone, outside any VM: the shipped one against the candidate, taking turns, best of 15 rounds each. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
unsigned long adler32_z(unsigned long, const uint8_t *, unsigned long), adler32_z_new(unsigned long, const uint8_t *, unsigned long);
static double t(void) { struct timespec x; clock_gettime(CLOCK_MONOTONIC, &x); return x.tv_sec * 1e9 + x.tv_nsec; }
int main(void) { static uint8_t b[80000]; for (int i = 0; i < 80000; i++) b[i] = rand(); long bad = 0;
  for (int i = 0; i < 200000; i++) { long n = rand() % 3000; const uint8_t *p = b + rand() % 70000; unsigned long a = rand() % 65521 | (unsigned long)(rand() % 65521) << 16; bad += adler32_z(a, p, n) != adler32_z_new(a, p, n); }
  printf("200000 random inputs, %ld differ\n", bad); int S[] = {64, 1000, 4000, 70000}; volatile unsigned long s = 0;
  for (int k = 0; k < 4; k++) { double o = 1e18, w = 1e18; int r = 20000000 / S[k] / 10 + 1;
    for (int j = 0; j < 15; j++) { double x = t(); for (int i = 0; i < r; i++) s += adler32_z(s & 0xffff, b, S[k]); double y = t(); for (int i = 0; i < r; i++) s += adler32_z_new(s & 0xffff, b, S[k]); double z = t(); if ((y - x) / r < o) o = (y - x) / r; if ((z - y) / r < w) w = (z - y) / r; }
    printf("%6d bytes: shipped %8.1f ns, candidate %8.1f ns, %.1fx\n", S[k], o, w, o / w); } }
