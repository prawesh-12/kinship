static unsigned long calls = 0;

unsigned long kinship_new(unsigned long a, const unsigned char *buf, unsigned long len) {
    (void)buf;
    (void)len;
    calls += 1;
    return a + calls;
}
