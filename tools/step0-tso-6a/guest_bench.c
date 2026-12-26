// Job 1's converted halo3.dll functions, the same object files, run as ordinary code and on a virtual CPU.
// Every run's memory and result are compared with the Intel reference stored in Job 1's case file.
#include "cases.h"
#include "guest.h"
#include <fcntl.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#define STOP(...) do { fprintf(stderr, "bench: " __VA_ARGS__); fputc('\n', stderr); exit(3); } while (0)
void y0_trap(void *c, uint64_t va, const char *why) { (void)c; (void)va; (void)why; __asm__ volatile("svc #3"); for (;;) {} }
uint64_t __stack_chk_guard = 0x5A17C0DE5A17C0DE;  // Job 1's objects expect these three from the system library
void __stack_chk_fail(void) { __asm__ volatile("svc #4"); for (;;) {} }
#undef bzero
void bzero(void *p, size_t n) {  // the virtual CPU has no system library
    char *c = p;
    for (; n >= 64; n -= 64, c += 64) __asm__ volatile("stp xzr,xzr,[%0]\n stp xzr,xzr,[%0,#16]\n stp xzr,xzr,[%0,#32]\n stp xzr,xzr,[%0,#48]" : : "r"(c) : "memory");
    for (; n >= 8; n -= 8, c += 8) __asm__ volatile("str xzr,[%0]" : : "r"(c) : "memory");
    for (; n; n--, c++) __asm__ volatile("strb wzr,[%0]" : : "r"(c) : "memory");
}
typedef void run_fn(const bench_head *, const bench_case *, int, uint64_t, uint64_t[2]);
run_fn safe_run, fexrule_run, switch_run, plain_run, barrier_run, reread_run, lanes_run;
static const struct { const char *name; run_fn *run; int inside, intel; } builds[] = {
    {"safe_software", safe_run, 0, 0}, {"safe_vector_barrier", barrier_run, 0, 0}, {"safe_vector_reread", reread_run, 0, 0},
    {"software_vectors_unordered", fexrule_run, 0, 0}, {"chip_switch_code_switch_off", switch_run, 0, 0}, {"no_order", plain_run, 0, 0},
    {"vcpu_no_order", plain_run, 1, 0}, {"vcpu_switch_code_switch_off", switch_run, 1, 0}, {"vcpu_INTEL_ORDER", switch_run, 1, 1}, {"vcpu_INTEL_ORDER_split_loads", lanes_run, 1, 1}};
enum { BUILDS = sizeof builds / sizeof *builds };
typedef struct { const bench_head *h; const bench_case *k; int which; run_fn *run; uint64_t ticks, x0[2]; } job;
static uint64_t ticks(void) { uint64_t t; __asm__ volatile("isb\n mrs %0, cntvct_el0\n isb" : "=r"(t)); return t; }
static void floats(int on) { uint64_t v; __asm__ volatile("mrs %0, fpcr" : "=r"(v)); v = on ? v | 2 : v & ~2ull; __asm__ volatile("msr fpcr, %0\nisb" : : "r"(v)); }
static void work(void *x) { job *j = x; floats(1); uint64_t t = ticks(); j->run(j->h, j->k, j->which, j->k->calls, j->x0); j->ticks = ticks() - t; floats(0); }
static void multiply(void *x) { uint64_t v = 3, t = ticks(); for (int i = 0; i < 1000000; i++) __asm__ volatile("mul %0, %0, %0" : "+r"(v)); ((job *)x)->ticks = ticks() - t; }
static uint64_t whole(uint64_t n) { return (n + 16383) & ~16383ull; }
static void place(uint64_t at, uint64_t size) {
    mach_vm_address_t a = at;
    if (mach_vm_allocate(mach_task_self(), &a, whole(size), VM_FLAGS_FIXED)) STOP("cannot place memory at %llx", at);
    guest_share((void *)at, whole(size), 1);
}
static int argc_; static char **argv_;
static void *bench(void *unused) {
    (void)unused;
    int samples = argc_ > 3 ? atoi(argv_[3]) : 60, fd = open(argv_[1], O_RDONLY), wrong = 0;
    struct stat st;
    if (fd < 0 || fstat(fd, &st)) STOP("no case file");
    const uint8_t *file = mmap(0, (size_t)st.st_size, PROT_READ, MAP_PRIVATE, fd, 0);
    FILE *out = fopen(argv_[2], "w");
    if (file == MAP_FAILED || !out) STOP("cannot open files");
    uint64_t top = sizeof(bench_head) + ((const bench_head *)(const void *)file)->cases * sizeof(bench_case), freq;
    bench_head *h = mmap(0, whole(top), PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    memcpy(h, file, top);
    const bench_case *cases = (const void *)(h + 1);
    const uint8_t *fills = file + top, *image = fills + FILLS * h->buffer_size;
    job *j = mmap(0, 16384, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    guest_start(); guest_share(h, whole(top), 1); guest_share(j, 16384, 1);
    place(h->image, h->image_size); place(h->buffer, h->buffer_size); place(h->stack, h->stack_size);
    memcpy((void *)h->image, image, h->image_size);
    guest_cpu g; guest_cpu_open(&g);
    __asm__("mrs %0, cntfrq_el0" : "=r"(freq));
    fprintf(out, "#timer,%llu\ncase,build,sample,ns,calls\n", freq);
    for (uint64_t n = 0; n < h->cases; n++) for (int s = -5; s < samples; s++) for (int q = 0; q < BUILDS; q++) {
        int b = (q + s + 5) % BUILDS;  // a different one goes first each time
        const bench_case *k = &cases[n];
        memcpy((void *)h->buffer, fills + k->fill * h->buffer_size, h->buffer_size);
        *j = (job){h, k, (int)n, builds[b].run, 0, {0, 0}};
        if (builds[b].inside) { guest_order(&g, builds[b].intel); guest_call(&g, work, j); } else work(j);
        int ok = digest((void *)h->buffer, h->buffer_size) == k->want_memory && j->x0[0] == k->want_x0 && j->x0[1] == k->want_x0_high;
        if (!ok) { wrong++; fprintf(out, "#WRONG,%s,%s\n", k->name, builds[b].name); }
        else if (s == samples - 1) fprintf(out, "#same,%s,%s\n", k->name, builds[b].name);
        if (s >= 0) fprintf(out, "%s,%s,%d,%.0f,%llu\n", k->name, builds[b].name, s, (double)j->ticks * 1e9 / (double)freq, k->calls);
    }
    for (int s = 0; s < 20; s++) {
        multiply(j); fprintf(out, "clock_check,no_order,%d,%.0f,1000000\n", s, (double)j->ticks * 1e9 / (double)freq);
        guest_call(&g, multiply, j); fprintf(out, "clock_check,vcpu_INTEL_ORDER,%d,%.0f,1000000\n", s, (double)j->ticks * 1e9 / (double)freq);
    }
    fprintf(out, "#done\n"); fclose(out);
    printf("%s: %d wrong\n", argv_[2], wrong);
    return 0;
}
int main(int n, char **v) {
    if (n < 3) STOP("usage: guest_bench CASES OUT.csv [SAMPLES]");
    argc_ = n; argv_ = v;
    pthread_t t; pthread_attr_t a;
    pthread_attr_init(&a); pthread_attr_setstacksize(&a, 8 << 20); pthread_attr_set_qos_class_np(&a, QOS_CLASS_USER_INTERACTIVE, 0);
    return pthread_create(&t, &a, bench, 0) || pthread_join(t, 0);
}
