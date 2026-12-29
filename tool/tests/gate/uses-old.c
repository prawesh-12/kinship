extern unsigned long kinship_old(unsigned long a, unsigned long b);

unsigned long kinship_new(unsigned long a, unsigned long b) {
    if (a > 1000)
        return kinship_old(a, b);
    return a * 3 + b;
}
