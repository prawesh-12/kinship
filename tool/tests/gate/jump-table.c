unsigned long kinship_new(unsigned long x) {
    switch (x & 15) {
        case 0: return 11;
        case 1: return 23;
        case 2: return 37;
        case 3: return 41;
        case 4: return 53;
        case 5: return 67;
        case 6: return 79;
        case 7: return 83;
        case 8: return 97;
        case 9: return 101;
        case 10: return 109;
        case 11: return 127;
        case 12: return 131;
        case 13: return 149;
        case 14: return 157;
        default: return 163;
    }
}
