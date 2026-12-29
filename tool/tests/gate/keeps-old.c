extern unsigned long kinship_old(unsigned long a);

unsigned long kinship_new(unsigned long *a) {
    *a = (unsigned long)kinship_old;
    return 0;
}
