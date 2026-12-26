// Runs our own arm64 functions on a virtual CPU inside this process, through Apple's public Hypervisor.framework.
// Shared memory appears at the same addresses, so pointers need no change. The program's own code and globals are copied in at
// guest_start: a global changed later is NOT seen on the other side. Share anonymous memory only (see guest.c), never a mapped
// file, code, or memory from Metal.
// hv_vcpu_types.h documents HV_SYS_REG_ACTLR_EL1 bit 1: "will cause the vcpu to use a TSO memory model".
#pragma once
#include <stdint.h>
typedef void guest_fn(void *);
typedef struct { uint64_t vcpu; void *exit; uint8_t *stack; uint64_t stack_size; } guest_cpu;
void guest_start(void);                                         // one VM for the process; gives it a copy of this program
void guest_share(void *at, uint64_t size, int write);           // lets the virtual CPUs see one range, never executable
void guest_cpu_open(guest_cpu *g);                              // one per thread, on that thread
void guest_order(guest_cpu *g, int intel);                      // the chip's Intel order, on or off
void guest_call(guest_cpu *g, guest_fn *fn, void *arg);         // run fn(arg) there and come back
void guest_cpu_close(guest_cpu *g);
uint64_t guest_feature(int which);                              // ID_AA64ISAR0/1 as the framework reports them
extern void guest_leave(void);                                  // called in guest code: a bare exit to the host and back
