#include "order.h"
#include SOURCE
#include "cases.h"
void CAT(NAME, _run)(const bench_head *h, const bench_case *k, int which, uint64_t calls, uint64_t x0[2]) {
    y0_ctx c = {0};
    c.mxcsr = 0x1f80;
    for (int i = 0; i < 16; i++) c.xmm[i].f[0] = k->start + (float)i / 8;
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
