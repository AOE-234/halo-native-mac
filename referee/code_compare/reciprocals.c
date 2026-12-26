// Checks every recorded reciprocal against what Intel's manual allows. Same rules as allowed() in reciprocals.py.
//   reciprocals rcp|rsqrt FRACTION_BITS FILE      exit 0: all allowed, 1: some are not, 2: could not check
//   reciprocals rcp|rsqrt FRACTION_BITS FILE NEW  writes NEW: where the manual names one answer and FILE has
//                                                 another, the manual's. Any other wrong answer stops it: exit 2
#include <fcntl.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

static float number(uint32_t v) { float f; memcpy(&f, &v, 4); return f; }

static int allowed(int rcp, uint32_t x, uint32_t y) {
    uint32_t sign = x & 0x80000000u, size = x & 0x7fffffff, got = y & 0x7fffffff;
    if (size > 0x7f800000) return y == (x | 0x400000);
    if (size < 0x800000) return y == (sign | 0x7f800000);
    if (!rcp && sign) return y == 0xffc00000;
    if (size == 0x7f800000) return y == sign;
    if ((y & 0x80000000u) != sign) return 0;
    if (rcp && size >= 0x7e800c01) return got == 0;
    if (rcp && size > 0x7e7fe800 && got == 0) return 1;
    if (!got || got >= 0x7f800000) return 0;
    double v = number(size), t = rcp ? 1 / v : 1 / sqrt(v);
    return fabs(number(got) - t) <= 1.5 / 4096 * t;
}

// The one answer the manual names for x, or 0 when it only limits the error.
static int named(int rcp, uint32_t x, uint32_t *y) {
    uint32_t sign = x & 0x80000000u, size = x & 0x7fffffff;
    if (size > 0x7f800000) *y = x | 0x400000;
    else if (size < 0x800000) *y = sign | 0x7f800000;
    else if (!rcp && sign) *y = 0xffc00000;
    else if (size == 0x7f800000 || (rcp && size >= 0x7e800c01)) *y = sign;
    else return 0;
    return 1;
}

static int rule(int rcp, int bits, const uint32_t *y, uint64_t n, const uint32_t *exponents, const char *path) {
    uint64_t by[6] = {0}, all = 0;
    uint32_t *new = malloc(n * 4);
    if (!new) return 2;
    for (uint64_t i = 0; i < n; i++) {
        int e = (int)(i >> bits) % 6;
        uint32_t x = (uint32_t)((i >> bits) / 6) << 31 | exponents[e] << 23 | (uint32_t)(i & ((1u << bits) - 1)) << (23 - bits);
        new[i] = y[i];
        if (allowed(rcp, x, y[i])) continue;
        if (!named(rcp, x, &new[i])) { fprintf(stderr, "%08x gives %08x: outside the limit, and not a case the manual names\n", x, y[i]); return 2; }
        by[e]++, all++;
    }
    FILE *f = fopen(path, "wb");
    if (!f || fwrite(new, 4, n, f) != n || fclose(f)) { fputs("cannot write\n", stderr); return 2; }
    printf("{\"replaced\":%llu,\"by_exponent\":{\"0\":%llu,\"126\":%llu,\"127\":%llu,\"253\":%llu,\"254\":%llu,\"255\":%llu}}\n",
           all, by[0], by[1], by[2], by[3], by[4], by[5]);
    return 0;
}

int main(int argc, char **argv) {
    static const uint32_t exponents[] = {0, 126, 127, 253, 254, 255};
    if (argc != 4 && argc != 5) return 2;
    int rcp = !strcmp(argv[1], "rcp"), bits = atoi(argv[2]), fd = open(argv[3], O_RDONLY);
    struct stat st;
    if (bits < 1 || bits > 23 || fd < 0 || fstat(fd, &st) || st.st_size != (48ll << bits)) { fputs("wrong size\n", stderr); return 2; }
    const uint32_t *y = mmap(0, st.st_size, PROT_READ, MAP_PRIVATE, fd, 0);
    if (y == MAP_FAILED) return 2;
    if (argc == 5) return rule(rcp, bits, y, 12ull << bits, exponents, argv[4]);
    uint64_t by[6] = {0}, all = 0, checked = 0;
    uint32_t first[2] = {0};
    double worst = 0;
    for (uint32_t s = 0; s < 2; s++)
        for (int e = 0; e < 6; e++)
            for (uint32_t f = 0; f < 1u << bits; f++, checked++) {
                uint32_t x = s << 31 | exponents[e] << 23 | f << (23 - bits), v = y[checked];
                if (!allowed(rcp, x, v)) { if (!all++) { first[0] = x; first[1] = v; } by[e]++; }
                if ((e == 1 || e == 2) && (rcp || !s)) {
                    double t = rcp ? 1 / (double)number(x) : 1 / sqrt(number(x)), g = fabs(number(v) / t - 1);
                    if (g > worst) worst = g;
                }
            }
    printf("{\"checked\":%llu,\"outside\":%llu,\"first_outside\":\"%08x gives %08x\",\"worst_error_times_4096\":%.6f,\"outside_by_exponent\":"
           "{\"0\":%llu,\"126\":%llu,\"127\":%llu,\"253\":%llu,\"254\":%llu,\"255\":%llu}}\n",
           checked, all, first[0], first[1], isfinite(worst) ? worst * 4096 : -1.0, by[0], by[1], by[2], by[3], by[4], by[5]);
    return all != 0;
}
