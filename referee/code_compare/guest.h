// The Intel registers as converted code sees them. Only the names used here matter: a converter
// brings its own header with the same names (decanter's y0ctx.h fits).
#ifndef GUEST_H
#define GUEST_H
#include <stdint.h>
#include <string.h>
typedef union { uint8_t b[16]; uint16_t w[8]; uint32_t d[4]; uint64_t q[2]; int8_t sb[16]; int16_t sw[8]; int32_t sd[4]; int64_t sq[2]; float f[4]; double g[2]; } y0_xmm;
typedef struct y0_ctx {
    uint64_t rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8, r9, r10, r11, r12, r13, r14, r15, rflags;
    uint32_t mxcsr;
    uint64_t gs_base, fs_base;
    y0_xmm xmm[16], ymmh[16];
} y0_ctx;
#endif
