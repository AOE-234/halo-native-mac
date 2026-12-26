// Does the chip's alternate float mode (FPCR.AH) give Intel's answers for "not a number" results?
// Intel SSE: a new NaN is negative (ffc00000); with NaN inputs the first operand wins, made quiet.
#include <stdint.h>
#include <stdio.h>
#include <string.h>
static uint32_t op(int k, uint32_t a, uint32_t b) {
    float x, y, r; uint32_t u; memcpy(&x, &a, 4); memcpy(&y, &b, 4);
    if (k == 0) __asm__ volatile("fadd %s0,%s1,%s2" : "=w"(r) : "w"(x), "w"(y));
    if (k == 1) __asm__ volatile("fmul %s0,%s1,%s2" : "=w"(r) : "w"(x), "w"(y));
    if (k == 2) __asm__ volatile("fdiv %s0,%s1,%s2" : "=w"(r) : "w"(x), "w"(y));
    if (k == 3) __asm__ volatile("fsqrt %s0,%s2" : "=w"(r) : "w"(x), "w"(y));
    if (k == 4) __asm__ volatile("fmin %s0,%s1,%s2" : "=w"(r) : "w"(x), "w"(y));
    memcpy(&u, &r, 4); return u;
}
int main(void) {
    static const struct { const char *what; int k; uint32_t a, b, intel; } t[] = {
        {"inf + -inf", 0, 0x7f800000, 0xff800000, 0xffc00000}, {"0 * inf", 1, 0, 0x7f800000, 0xffc00000}, {"0 / 0", 2, 0, 0, 0xffc00000},
        {"sqrt(-1)", 3, 0, 0xbf800000, 0xffc00000}, {"quiet NaN 1 + quiet NaN 2", 0, 0x7fc00001, 0x7fc00002, 0x7fc00001},
        {"quiet NaN 1 + signalling NaN 2", 0, 0x7fc00001, 0x7f800002, 0x7fc00001}, {"1 + quiet NaN 2", 0, 0x3f800000, 0x7fc00002, 0x7fc00002},
        {"min(1, NaN)", 4, 0x3f800000, 0x7fc00002, 0x7fc00002}, {"min(NaN, 1)", 4, 0x7fc00002, 0x3f800000, 0x3f800000},
        {"min(-0, +0)", 4, 0x80000000, 0, 0}};
    for (int mode = 0; mode < 2; mode++) {
        uint64_t old, now, set;
        __asm__ volatile("mrs %0, fpcr" : "=r"(old));
        set = mode ? old | 2 : old;
        __asm__ volatile("msr fpcr, %0\n isb\n mrs %1, fpcr" : "+r"(set), "=r"(now));
        uint32_t got[10];
        for (int i = 0; i < 10; i++) got[i] = op(t[i].k, t[i].a, t[i].b);
        __asm__ volatile("msr fpcr, %0" : : "r"(old));
        printf("AH %s (fpcr %llx)\n", mode ? "on" : "off", now);
        for (int i = 0; i < 10; i++) printf("  %-32s %08x  Intel %08x  %s\n", t[i].what, got[i], t[i].intel, got[i] == t[i].intel ? "same" : "DIFFERENT");
    }
}
