// What the borrowed C (see README.md) needs around it. Ours: decanter's host.h had its own loader and dispatcher here.
#pragma once
#include "hn_abi.h"
#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef hn_guest_ctx y0_ctx;
typedef hn_xmm y0_xmm;

// Arguments and result of a Windows function, with the return address still at [rsp].
#define ARG(c, i) ((i) == 0 ? (c)->rcx : (i) == 1 ? (c)->rdx : (i) == 2 ? (c)->r8 : (i) == 3 ? (c)->r9 : *(uint64_t*)((c)->rsp + 8 + 8 * (i)))
#define RET(c, v) do { (c)->rax = (uint64_t)(v); } while (0)

// The registers of the game code that called the function running now. Per thread, and right for fibers as well, because
// every entry sets it.
extern __thread y0_ctx* y0_tls_ctx;
// Makes hn_w32_NAME, a hn_guest_fn: it takes the return address off itself (hn-abi's calling rule).
#define HN_EXPORT(name) void hn_w32_##name(y0_ctx* c) { y0_tls_ctx = c; h_##name(c); c->rsp += 8; }

// Prints and ends with exit code 70.
_Noreturn void y0_fatal(const char* fmt, ...) __attribute__((format(printf, 1, 2)));
// Only with HN_WIN32_TRACE set.
void y0_log(const char* fmt, ...) __attribute__((format(printf, 1, 2)));
// Ends the program with one of hn-abi's exit codes and a sentence.
_Noreturn void hn_w32_stop(int code, const char* what);

// Calls game code. The caller's argument registers are the same afterwards, because ARG is read after calls too.
uint64_t y0_guest_call(y0_ctx* c, uint64_t va, int n, const uint64_t* args);

// Game memory, from hn-win32's one allocator (heap.rs). Null when there is no more. Zero bytes are allowed.
void* hn_guest_alloc(uint64_t size, int zero);
void* hn_guest_realloc(void* p, uint64_t size, int zero);
// 0 if this is not a live allocation. Null is fine.
int hn_guest_free(void* p);

// The turn (hn-abi's TurnScheduler). Game memory is only touched while holding it, and nothing waits while holding it.
void hn_turn_leave(void);
void hn_turn_enter(void);
void hn_turn_give_way(void);
// Something that may take long, without the turn. errno survives.
#define HN_WITHOUT_TURN(work) ({ hn_turn_leave(); __typeof__(work) r_ = (work); int e_ = errno; hn_turn_enter(); errno = e_; r_; })
