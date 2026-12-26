// What decanter's converted code calls. Everything that belongs to the app stops with its name.
#include "y0ctx.h"
#include "y0rt.h"
#include "y0eh.h"
_Noreturn void hn_stop(const char *text, ...);
void (*hn_find(uint64_t address))(y0_ctx *);
void y0_trap(y0_ctx *c, uint64_t va, const char *why) { (void)c; hn_stop("%s at %llx", why, va); }
void y0_fault(y0_ctx *c, uint64_t va, uint32_t code) { (void)c; hn_stop("exception %x at %llx", code, va); }
void y0_dispatch(y0_ctx *c, uint64_t target) { hn_find(target)(c); }
void y0_dispatch_ic(y0_ctx *c, uint64_t target, const y0_ic_ent **slot) { (void)slot; y0_dispatch(c, target); }
void y0_eh_enter(y0_eh_frame *f, y0_ctx *c, uint32_t s, uint32_t e) { (void)f; (void)c; (void)s; (void)e; }
void y0_eh_leave(y0_eh_frame *f) { (void)f; }
_Noreturn void y0_resume_at(y0_ctx *c, uint64_t va) { (void)c; hn_stop("resumes after an exception at %llx", va); }
void y0_cpuid(y0_ctx *c) { (void)c; hn_stop("cpuid"); }
void y0_set_mxcsr(y0_ctx *c) { (void)c; } // the value stays in the registers. The app also changes the chip's mode
uint64_t y0_rdtsc(y0_ctx *c) { (void)c; hn_stop("rdtsc"); }
void y0_fastfail(y0_ctx *c, uint64_t va) { (void)c; hn_stop("int 29h at %llx", va); }
