#include SOURCE
#include "cases.h"
void CAT(NAME, _run)(const bench_head *h, const bench_case *k, int which, uint64_t calls, uint64_t x0[2]) {
    ctx_t c = {0};
    c.mxcsr = 0x1f80;
    for (int i = 0; i < 16; i++) c.x[i].f32[0] = k->start + (float)i / 8;
    xmm_t start[6];
    memcpy(start, c.x, sizeof start);
    for (uint64_t n = 0; n < calls; n++) {
        stack_frame(h->sp, h->buffer);
        c.r[RCX] = k->arg[0]; c.r[RDX] = k->arg[1]; c.r[R8] = k->arg[2]; c.r[R9] = k->arg[3];
        c.r[RAX] = c.r[R10] = c.r[R11] = 0;
        memcpy(c.x, start, sizeof start);
        c.r[RSP] = h->sp;
        table[which](&c);
    }
    x0[0] = c.x[0].u64[0]; x0[1] = c.x[0].u64[1];
}
