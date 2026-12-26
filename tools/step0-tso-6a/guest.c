#include "guest.h"
#include <Hypervisor/Hypervisor.h>
#include <mach-o/dyld.h>
#include <mach-o/loader.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#define STOP(...) do { fprintf(stderr, "guest: " __VA_ARGS__); fputc('\n', stderr); exit(3); } while (0)
#define OK(x) do { hv_return_t r_ = (x); if (r_) STOP("%s: %#x", #x, (unsigned)r_); } while (0)
enum { PAGE = 16384, TABLES = 4096 };
static pthread_mutex_t table_lock = PTHREAD_MUTEX_INITIALIZER;  // threads open their CPUs at the same time
static uint64_t *tables; static uint64_t used = 1, next_ipa, tables_ipa;

// Entry: x0 argument, x9 function, in user mode (EL0) like any program. SVC and faults arrive at a vector (EL1), which
// leaves to the host; if the host resumes, ERET carries on after the SVC.
__asm__(".text\n.p2align 11\n_guest_vectors:\n.rept 16\n hvc #1\n eret\n .p2align 7\n.endr\n"
        ".globl _guest_enter\n_guest_enter:\n blr x9\n svc #0\n b .\n"
        ".globl _guest_leave\n_guest_leave:\n svc #2\n ret\n");
static int kernel_mode(void) { static int k = -1; if (k < 0) k = getenv("GUEST_EL1") != 0; return k; }  // for comparing the two
extern char guest_vectors[], guest_enter[];

static uint64_t *step(uint64_t *t, uint64_t i) {
    if (!t[i]) { if (used == TABLES) STOP("page tables full"); t[i] = (tables_ipa + used++ * PAGE) | 3; }
    return tables + ((t[i] & 0xFFFFFFFFC000ull) - tables_ipa) / 8;
}
static uint64_t give(void *at, uint64_t size, hv_memory_flags_t f) {
    uint64_t ipa = next_ipa;
    OK(hv_vm_map(at, ipa, size, f));
    next_ipa += size;
    return ipa;
}
static void show(uint64_t va, void *from, uint64_t size, hv_memory_flags_t f) {  // from: the memory behind address va
    if ((va | size) & (PAGE - 1)) STOP("not page aligned: %llx %llx", va, size);
    uint64_t ipa = give(from, size, f), bits = 3 | 3 << 8 | 1 << 10 | (kernel_mode() ? 0 : 1 << 6);
    if (!(f & HV_MEMORY_WRITE)) bits |= 1 << 7;
    if (!(f & HV_MEMORY_EXEC)) bits |= 3ull << 53;
    for (uint64_t o = 0; o < size; o += PAGE, va += PAGE) {
        uint64_t *l2 = step(tables, va >> 36 & 2047), *l3 = step(l2, va >> 25 & 2047);
        l3[va >> 14 & 2047] = (ipa + o) | bits;
    }
}
void guest_share(void *at, uint64_t size, int write) {
    pthread_mutex_lock(&table_lock);
    show((uint64_t)at, at, size, HV_MEMORY_READ | (write ? HV_MEMORY_WRITE : 0));
    pthread_mutex_unlock(&table_lock);
}
void guest_start(void) {
    uint32_t bits;
    hv_vm_config_t c = hv_vm_config_create();
    OK(hv_vm_config_get_max_ipa_size(&bits)); OK(hv_vm_config_set_ipa_size(c, bits));
    OK(hv_vm_create(c));
    tables = mmap(0, TABLES * PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (tables == MAP_FAILED) STOP("no memory");
    next_ipa = 1 << 24;
    tables_ipa = give(tables, TABLES * PAGE, HV_MEMORY_READ | HV_MEMORY_WRITE);
    const struct mach_header_64 *h = (const void *)_dyld_get_image_header(0);
    uint64_t slide = (uint64_t)_dyld_get_image_vmaddr_slide(0);
    const struct load_command *l = (const void *)(h + 1);
    for (uint32_t i = 0; i < h->ncmds; i++, l = (const void *)((const char *)l + l->cmdsize)) {
        const struct segment_command_64 *s = (const void *)l;
        if (l->cmd != LC_SEGMENT_64 || !s->initprot || !strcmp(s->segname, "__LINKEDIT")) continue;
        int code = s->initprot & 4, data = !strcmp(s->segname, "__DATA");
        // Only ordinary anonymous memory may go into the VM. Sharing pages that belong to a file or to signed code is refused
        // here at best; microlift/rosemary (docs/design/hypervisor-companion.md) reports that it can panic the whole Mac.
        // So the VM gets its own copy of each segment at the same address, sealed read-only unless it is __DATA.
        void *from = mmap(0, s->vmsize, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
        if (from == MAP_FAILED) STOP("no memory");
        memcpy(from, (void *)(s->vmaddr + slide), s->vmsize);
        show(s->vmaddr + slide, from, s->vmsize, HV_MEMORY_READ | (code ? HV_MEMORY_EXEC : 0) | (data ? HV_MEMORY_WRITE : 0));
    }
}
void guest_cpu_open(guest_cpu *g) {
    hv_vcpu_exit_t *e;
    OK(hv_vcpu_create(&g->vcpu, &e, 0));
    g->exit = e; g->stack_size = 1 << 20;
    g->stack = mmap(0, g->stack_size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    guest_share(g->stack, g->stack_size, 1);
    uint32_t bits; OK(hv_vm_config_get_max_ipa_size(&bits));
    uint64_t ips = bits >= 48 ? 5 : bits >= 44 ? 4 : bits >= 42 ? 3 : bits >= 40 ? 2 : bits >= 36 ? 1 : 0;
#define SET(r, v) OK(hv_vcpu_set_sys_reg(g->vcpu, HV_SYS_REG_##r, (v)))
    SET(MAIR_EL1, 0xFF);
    SET(TCR_EL1, 17 | 1 << 8 | 1 << 10 | 3 << 12 | 2 << 14 | 1 << 23 | ips << 32);  // 47-bit addresses, 16 KB pages
    SET(TTBR0_EL1, tables_ipa);
    SET(VBAR_EL1, (uint64_t)guest_vectors);
    SET(CPACR_EL1, 3 << 20); SET(CNTKCTL_EL1, 3);  // vectors and the clock are open to user mode
    SET(SCTLR_EL1, 0x30D00800 | 1 | 4 | 1 << 12);
    OK(hv_vcpu_set_vtimer_mask(g->vcpu, true));
}
void guest_order(guest_cpu *g, int intel) {
    uint64_t now;
    SET(ACTLR_EL1, intel ? 2 : 0);
    OK(hv_vcpu_get_sys_reg(g->vcpu, HV_SYS_REG_ACTLR_EL1, &now));
    if ((now & 2) != (intel ? 2u : 0)) STOP("the order bit did not stick: %llx", now);
}
void guest_call(guest_cpu *g, guest_fn *fn, void *arg) {
    hv_vcpu_exit_t *e = g->exit;
    uint64_t top = (uint64_t)g->stack + g->stack_size - 64;
    SET(SP_EL1, top); SET(SP_EL0, top);
    OK(hv_vcpu_set_reg(g->vcpu, HV_REG_X0, (uint64_t)arg)); OK(hv_vcpu_set_reg(g->vcpu, HV_REG_X9, (uint64_t)fn));
    OK(hv_vcpu_set_reg(g->vcpu, HV_REG_PC, (uint64_t)guest_enter)); OK(hv_vcpu_set_reg(g->vcpu, HV_REG_CPSR, kernel_mode() ? 0x3C5 : 0x3C0));
    for (;;) {
        OK(hv_vcpu_run(g->vcpu));
        uint64_t syndrome = e->exception.syndrome, pc = 0, esr = 0, far = 0, elr = 0;
        if (e->reason == HV_EXIT_REASON_EXCEPTION && syndrome >> 26 == 0x16) {
            OK(hv_vcpu_get_sys_reg(g->vcpu, HV_SYS_REG_ESR_EL1, &esr));
            if (esr >> 26 == 0x15 && (esr & 0xFFFF) == 0) return;
            if (esr >> 26 == 0x15 && (esr & 0xFFFF) == 2) continue;
        }
        hv_vcpu_get_reg(g->vcpu, HV_REG_PC, &pc); hv_vcpu_get_sys_reg(g->vcpu, HV_SYS_REG_ESR_EL1, &esr);
        hv_vcpu_get_sys_reg(g->vcpu, HV_SYS_REG_FAR_EL1, &far); hv_vcpu_get_sys_reg(g->vcpu, HV_SYS_REG_ELR_EL1, &elr);
        STOP("stopped: reason %u syndrome %llx address %llx pc %llx; inside: esr %llx far %llx elr %llx", e->reason, syndrome,
             e->exception.virtual_address, pc, esr, far, elr);
    }
}
void guest_cpu_close(guest_cpu *g) { OK(hv_vcpu_destroy(g->vcpu)); }
uint64_t guest_feature(int which) {
    uint64_t v = 0;
    hv_vcpu_config_t c = hv_vcpu_config_create();
    OK(hv_vcpu_config_get_feature_reg(c, which ? HV_FEATURE_REG_ID_AA64ISAR1_EL1 : HV_FEATURE_REG_ID_AA64ISAR0_EL1, &v));
    return v;
}
