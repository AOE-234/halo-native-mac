// Job 1's build with one change to 16-byte loads. Everything else is Job 1's order.h and converted source, untouched.
// BARRIER, REREAD: the safe software build. Stores stay as two STLRs, because a store barrier costs more (order_ops.c).
// LANES: the chip-switch build, reading 16 bytes as four 4-byte pieces. An experiment, not for use: it shows how much time goes
//   on wide reads of freshly written narrow values, but Intel promises whole 8-byte pieces, which this breaks.
#ifdef LANES
#define ORDER_SWITCH
#else
#define ORDER_SOFTWARE
#endif
#define NAN_BY_CHIP
#define WHOLE_VECTORS
#include "order.h"
#ifdef LANES
Y0I y0_xmm whole_load(uint64_t a) {
    uint32x4_t v;
    __asm__ volatile("ldr %s0,[%1]\n ld1 {%0.s}[1],[%2]\n ld1 {%0.s}[2],[%3]\n ld1 {%0.s}[3],[%4]" : "=&w"(v) : "r"(a), "r"(a + 4), "r"(a + 8), "r"(a + 12) : "memory");
    return y0_xd(v);
}
#undef Y0_LD
#define Y0_LD(T, a) ({ T v_; uint64_t a_ = (a); if (sizeof(T) == 16) { y0_xmm w_ = whole_load(a_); memcpy(&v_, &w_, sizeof(T) == 16 ? 16 : 0); } else BY_SIZE(VLD, T) v_; })
#elif defined BARRIER  // one whole load, then DMB ISHLD: earlier loads before every later load and store
Y0I y0_xmm whole_load(uint64_t a) {
    uint32x4_t v = *(const volatile uint32x4_t *)a;
    __asm__ volatile("dmb ishld" : : : "memory");
    return y0_xd(v);
}
#elif defined REREAD  // one whole load for the value, then ordered re-reads of both halves, results thrown away
Y0I y0_xmm whole_load(uint64_t a) {
    if (__builtin_expect(a & 7, 0)) return load16(a);
    uint32x4_t v; uint64_t t;
    __asm__ volatile("ldr %q0, [%2]\n ldapr %1, [%2]\n ldapur %1, [%2, #8]" : "=&w"(v), "=&r"(t) : "r"(a) : "memory");
    return y0_xd(v);
}
#endif
#define load16 whole_load
#include SOURCE
#include "cases.h"
void CAT(NAME, _run)(const bench_head *h, const bench_case *k, int which, uint64_t calls, uint64_t x0[2]) {  // as in run_decanter.c
    y0_ctx c = {0};
    c.mxcsr = 0x1f80;
    for (int i = 0; i < 16; i++) c.xmm[i].f[0] = 0.5f + (float)i / 8;
    y0_xmm start[6];
    memcpy(start, c.xmm, sizeof start);
    for (uint64_t n = 0; n < calls; n++) {
        stack_frame(h->sp, h->buffer);
        c.rcx = k->arg[0]; c.rdx = k->arg[1]; c.r8 = k->arg[2]; c.r9 = k->arg[3];
        c.rax = c.r10 = c.r11 = 0;
        memcpy(c.xmm, start, sizeof start);
        c.rsp = h->sp;
        table[which](&c);
    }
    x0[0] = c.xmm[0].q[0]; x0[1] = c.xmm[0].q[1];
}
