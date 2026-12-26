// What converted code calls, for the referee's comparison (referee/code_compare). What belongs to the app stops with its name.
#include "converted.h"
_Noreturn void hn_stop(const char *text, ...);
void (*hn_find(uint64_t address))(y0_ctx *);
void y0_trap(y0_ctx *c, uint64_t va, const char *why) { (void)c; hn_stop("%s at %llx", why, va); }
void y0_fault(y0_ctx *c, uint64_t va, uint32_t code) { (void)c; hn_stop("exception %x at %llx", code, va); }
void y0_dispatch(y0_ctx *c, uint64_t target) { hn_find(target)(c); }
void y0_cpuid(y0_ctx *c) { (void)c; hn_stop("cpuid"); }
void y0_set_mxcsr(y0_ctx *c) { (void)c; }  // the value stays in the registers; the app also changes the chip's mode
uint64_t y0_rdtsc(y0_ctx *c) { (void)c; hn_stop("rdtsc"); }
void y0_fastfail(y0_ctx *c, uint64_t va) { (void)c; hn_stop("int 29h at %llx", va); }
uint32_t solo_wanted, solo_waiting;  // nobody else is here
void solo_give_way(void) { hn_stop("gives way to nobody"); }
void solo_wait_again(void) { hn_stop("waits for nobody"); }
hn_slot_table hn_slot_tables[32];
void (*hn_guest_function(uint64_t target))(y0_ctx *) { (void)target; return 0; }
