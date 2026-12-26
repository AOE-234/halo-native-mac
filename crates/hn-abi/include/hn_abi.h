// What converted C and the app agree on: hn-abi's Rust, said in C. Both sides check the same offsets.
#pragma once
#include <stddef.h>
#include <stdint.h>

typedef union hn_xmm {
    uint8_t b[16]; uint16_t w[8]; uint32_t d[4]; uint64_t q[2]; float f[4]; double g[2];
} hn_xmm;

// The layout of y0_ctx in decanter's include/y0ctx.h, so converted code can use either name.
typedef struct hn_guest_ctx {
    uint64_t rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi;
    uint64_t r8, r9, r10, r11, r12, r13, r14, r15;
    uint64_t rip, rflags;
    uint32_t fundef, mxcsr;
    uint64_t gs_base, fs_base;
    hn_xmm xmm[16];
    uint8_t x87[512];
    void *host;
    uint64_t mm[8];
    hn_xmm ymmh[16];
} hn_guest_ctx;

// Starts with the return address at [rsp] and ends as after `ret`, with rsp 8 higher.
typedef void hn_guest_fn(hn_guest_ctx *ctx);

typedef struct hn_converted_function { uint32_t rva, reserved; hn_guest_fn *call; } hn_converted_function;
typedef struct hn_converted_image {
    const char *name;
    uint8_t file_sha256[32];
    uint64_t base, preferred_base;
    uint32_t size, entry_rva;
    const hn_converted_function *functions;
    size_t function_count;
} hn_converted_image;

#define HN_CHECK(type, field, at) _Static_assert(offsetof(type, field) == (at), #type "." #field)
_Static_assert(sizeof(hn_guest_ctx) == 1264 && _Alignof(hn_guest_ctx) == 8, "hn_guest_ctx");
HN_CHECK(hn_guest_ctx, rsp, 32);
HN_CHECK(hn_guest_ctx, r8, 64);
HN_CHECK(hn_guest_ctx, rip, 128);
HN_CHECK(hn_guest_ctx, rflags, 136);
HN_CHECK(hn_guest_ctx, fundef, 144);
HN_CHECK(hn_guest_ctx, mxcsr, 148);
HN_CHECK(hn_guest_ctx, gs_base, 152);
HN_CHECK(hn_guest_ctx, fs_base, 160);
HN_CHECK(hn_guest_ctx, xmm, 168);
HN_CHECK(hn_guest_ctx, x87, 424);
HN_CHECK(hn_guest_ctx, host, 936);
HN_CHECK(hn_guest_ctx, mm, 944);
HN_CHECK(hn_guest_ctx, ymmh, 1008);
_Static_assert(sizeof(hn_converted_function) == 16 && sizeof(hn_converted_image) == 80, "converted image");
HN_CHECK(hn_converted_image, file_sha256, 8);
HN_CHECK(hn_converted_image, base, 40);
HN_CHECK(hn_converted_image, preferred_base, 48);
HN_CHECK(hn_converted_image, size, 56);
HN_CHECK(hn_converted_image, entry_rva, 60);
HN_CHECK(hn_converted_image, functions, 64);
HN_CHECK(hn_converted_image, function_count, 72);
#undef HN_CHECK

// Prints the name and ends with exit code 70.
_Noreturn void hn_loud_stop(const char *name);

// The hooked places of an engine, in the order of its list in referee/hooks/. The linked hook library defines them.
void hn_hook_0(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_1(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_2(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_3(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_4(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_5(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_6(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_7(hn_guest_ctx *ctx, hn_guest_fn *original);
void hn_hook_8(hn_guest_ctx *ctx, hn_guest_fn *original);
uint8_t *hn_thread_block(uint32_t index);

// Calls game code at an address and comes back, as the Intel instruction `call target` does. Defined by hn-image (P1.4).
// IT PUSHES THE RETURN ADDRESS ITSELF; THE CALLER MUST NOT. With S for rsp at the call:
//   the caller sets rsp = S on a 16-byte line, 32 free bytes at [S], arguments five and up at [S+0x20] and up;
//   the target starts with rsp = S-8 and the host's return address at [S-8], and takes it off again;
//   the caller gets rsp = S back: net change 0. Anything else stops loudly, as does an unknown target.
// Not for converted code: its calls have pushed their real return address already and use the converter's dispatcher.
void hn_call_guest(hn_guest_ctx *ctx, uint64_t target);

// Shows every live allocation, by rising address. The caller holds the turn. Defined by hn-win32 (P1.4).
typedef struct hn_live_allocation { uint64_t address, size, asked_by; } hn_live_allocation;
void hn_live_allocations(void (*see)(void *context, const hn_live_allocation *allocation), void *context);
