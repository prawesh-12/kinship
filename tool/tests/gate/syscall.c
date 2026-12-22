unsigned long kinship_new(unsigned long a) {
    unsigned long out;
    __asm__ volatile("syscall" : "=a"(out) : "0"(a) : "rcx", "r11", "memory");
    return out;
}
