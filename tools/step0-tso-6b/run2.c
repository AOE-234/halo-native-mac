// One build of the 14 functions. Compiled once per variant with NAME, SOURCE and the switches of order.h and order2.h.
#include "order.h"
#include "order2.h"
#include SOURCE
#include "cases.h"
void CAT(NAME, _run)(const bench_head *h, const bench_case *k, int which, uint64_t calls, uint64_t x0[2]) {
    y0_ctx c = {0};
    c.mxcsr = 0x1f80;
    for (int i = 0; i < 16; i++) c.xmm[i].f[0] = 0.5f + (float)i / 8;
    y0_xmm start[6];
    memcpy(start, c.xmm, sizeof start);
#ifdef DIRECT  // as game code calls game code, and as the translator's own test calls it: arguments already in registers
    enter *go = entries[which];
    const uint32x4_t v0 = y0_vd(start[0]), v1 = y0_vd(start[1]), v2 = y0_vd(start[2]), v3 = y0_vd(start[3]);
    for (uint64_t n = 0; n < calls; n++) {
        stack_frame(h->sp, h->buffer);
        c.xmm[4] = start[4]; c.xmm[5] = start[5];
        go(&c, 0, k->arg[0], k->arg[1], 0, h->sp, 0, 0, 0, k->arg[2], k->arg[3], 0, 0, 0, 0, 0, 0, v0, v1, v2, v3);
    }
    x0[0] = c.xmm[0].q[0]; x0[1] = c.xmm[0].q[1];
    return;
#endif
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
