// What every converted file includes: the registers as arguments, frames in C variables, turns, hooks.
#pragma once
#include "y0ctx.h"
#include "y0rt.h"

#define NONE __attribute__((preserve_none))  // most arguments in registers, none kept for the caller
// Every g_ function: the register block, the sixteen general registers, xmm0 to xmm3. Hands back rax.
typedef NONE uint64_t y0_converted(y0_ctx *restrict, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
    uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint32x4_t, uint32x4_t, uint32x4_t, uint32x4_t);
// Read-only slot table exported by hn-image (crates/hn-image/src/loader.rs) for inline indirect-call dispatch.
typedef struct hn_slot_table { const uint32_t *dense; uint64_t base; uint32_t first, len; } hn_slot_table;
_Static_assert(sizeof(hn_slot_table) == 24 && offsetof(hn_slot_table, dense) == 0 && offsetof(hn_slot_table, base) == 8 && offsetof(hn_slot_table, first) == 16 && offsetof(hn_slot_table, len) == 20, "hn_slot_table");
extern hn_slot_table hn_slot_tables[32];
void (*hn_guest_function(uint64_t target))(y0_ctx *);
#define CHECK_RETURN(c, slot, ra) do { if (__builtin_expect(Y0_LDP(uint64_t, (slot)) != (ra), 0)) y0_trap((c), (ra), "return address modified by callee"); } while (0)

// --- a stack frame in C variables (convert/frames.py). Every offset counts from the entry stack pointer and is a constant.
//     F: only the variables. W: a store that also goes to the real stack. R: a load that has to come from there.
#define FRAME(below) enum { frame_below = (below) }; const uint64_t frame_top = _g_rsp; _Alignas(16) uint8_t frame[frame_below + 40]; (void)frame_top; (void)frame
#define Y0_LDF(T, off) ({ T v_; memcpy(&v_, frame + frame_below + (off), sizeof v_); v_; })
#define Y0_LDR(T, off) Y0_LDP(T, frame_top + (int64_t)(off))
#define Y0_STF(T, off, x) do { T w_ = (x); memcpy(frame + frame_below + (off), &w_, sizeof w_); } while (0)
#define Y0_STW(T, off, x) do { T w_ = (x); memcpy(frame + frame_below + (off), &w_, sizeof w_); memcpy((void *)(frame_top + (int64_t)(off)), &w_, sizeof w_); } while (0)

// --- turns. hn-turn (P1.3) has these. A turn lasts 100 microseconds while others wait; then solo_wanted is set.
extern uint32_t solo_wanted, solo_waiting;  // another thread should get the turn now; another thread waits
void solo_give_way(void);    // both keep every register but x16, x17 and x30
void solo_wait_again(void);
#define LOOK_AT(word, call) ({ __label__ slow_; __asm__ goto("ldr w16, [%0]\n cbnz w16, %l1" : : "r"(&word) : "x16", "memory" : slow_); \
    if (0) { slow_: __attribute__((cold)); __asm__ volatile("bl _" #call : : : "x16", "x17", "x30", "memory"); } (void)0; })
#define LOOP_HEAD LOOK_AT(solo_wanted, solo_give_way)
#define FUNCTION_HEAD LOOP_HEAD
#define WAIT_AGAIN LOOK_AT(solo_waiting, solo_wait_again)  // on the way back in a loop that only waits for another thread (waits.py)

// --- hooks (convert/hooks.py). The register block has one layout and two names.
#define HOOK(n) Y0I void y0_hook_##n(y0_ctx *c, void (*original)(y0_ctx *)) { hn_hook_##n((hn_guest_ctx *)c, (hn_guest_fn *)original); }
HOOK(0) HOOK(1) HOOK(2) HOOK(3) HOOK(4) HOOK(5) HOOK(6) HOOK(7) HOOK(8)
#undef HOOK
