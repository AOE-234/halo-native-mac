// Times every converted build of every case. Runs on its own, or inside Halo Couch's signed loader
// (as a Wine helper library), which is the only program here macOS lets use the chip's Intel order.
#include "cases.h"
#include "y0ctx.h"
#include "i08rt.h"
#include "y0eh.h"
#include <fcntl.h>
#include <mach/mach.h>
#include <mach/mach_traps.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define STOP_LOUDLY(...) do { fprintf(stderr, "bench: " __VA_ARGS__); fputc('\n', stderr); _exit(3); } while (0)
void y0_trap(y0_ctx *c, uint64_t va, const char *why) { (void)c; STOP_LOUDLY("trap at %llx: %s", va, why); }
void y0_fault(y0_ctx *c, uint64_t va, uint32_t code) { (void)c; STOP_LOUDLY("fault at %llx: %x", va, code); }
void y0_dispatch(y0_ctx *c, uint64_t va) { (void)c; STOP_LOUDLY("unknown code %llx", va); }
void y0_cpuid(y0_ctx *c) { (void)c; STOP_LOUDLY("cpuid"); }
// Stand-ins for decanter's bookkeeping in functions with exception handlers (no exception is thrown here).
static __thread y0_eh_frame *eh_top;
void y0_eh_enter(y0_eh_frame *f, y0_ctx *c, uint32_t a, uint32_t b) { f->c = c; f->start = a; f->end = b; f->entry_rsp = c->rsp; f->resume = 0; f->prev = eh_top; eh_top = f; }
void y0_eh_leave(y0_eh_frame *f) { eh_top = f->prev; }
uint64_t y0_rdtsc(y0_ctx *c) { (void)c; STOP_LOUDLY("rdtsc"); }
void y0_set_mxcsr(y0_ctx *c) { (void)c; STOP_LOUDLY("mxcsr"); }
void i08_dispatch(ctx_t *c, uint64_t va) { (void)c; STOP_LOUDLY("unknown code %llx", va); }
void i08_unimplemented(ctx_t *c, uint64_t rva, const char *w) { (void)c; STOP_LOUDLY("unconverted %llx: %s", rva, w); }
void i08_trap(ctx_t *c, uint64_t rva, const char *w) { (void)c; STOP_LOUDLY("trap %llx: %s", rva, w); }
void i08_jump_unknown(ctx_t *c, uint64_t rva, uint64_t t) { (void)c; STOP_LOUDLY("unknown jump %llx to %llx", rva, t); }

// The chip's own switch for Intel NaN, min and max rules (FPCR.AH, open to every program).
static void intel_floats(int on) {
    uint64_t v;
    __asm__ volatile("mrs %0, fpcr" : "=r"(v));
    v = on ? v | 2 : v & ~2ull;
    __asm__ volatile("msr fpcr, %0\nisb" : : "r"(v));
}

typedef void run_fn(const bench_head *, const bench_case *, int, uint64_t, uint64_t[2]);
run_fn safe_run, stock_run, stockplain_run, nancheck_run, fexrule_run, handlers_run, switch_run, plain_run, i08_run;
static const struct { const char *name; run_fn *run; int order, floats; } builds[] = {
    {"safe_software", safe_run, 0, 1}, {"software_vectors_unordered", fexrule_run, 0, 1}, {"decanter_as_shipped", stock_run, 0}, {"decanter_as_shipped_with_handlers", handlers_run, 0}, {"chip_switch", switch_run, 1, 1},
    {"chip_switch_code_switch_off", switch_run, 0, 1}, {"no_order", plain_run, 0, 1}, {"no_order_nan_checks", nancheck_run, 0}, {"no_order_decanter_as_shipped", stockplain_run, 0}, {"no_order_i08", i08_run, 0},
};
enum { BUILDS = sizeof builds / sizeof *builds };

static void place(uint64_t at, uint64_t size) {
    mach_vm_address_t a = at;
    extern kern_return_t mach_vm_allocate(vm_map_t, mach_vm_address_t *, mach_vm_size_t, int);
    if (mach_vm_allocate(mach_task_self(), &a, size, VM_FLAGS_FIXED)) STOP_LOUDLY("cannot place memory at %llx", at);
}
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static uint64_t clock_check(void) {  // a chain of a million multiplies: the same work in every runner
    uint64_t x = 3, t = now();
    for (int i = 0; i < 1000000; i++) __asm__ volatile("mul %0, %0, %0" : "+r"(x));
    return now() - t;
}

// Two threads, plain instructions: how often does a reader see the second write but not the first?
static struct { _Alignas(256) volatile uint64_t a; _Alignas(256) volatile uint64_t b; } *pairs;
static _Alignas(256) volatile int round_no;
static int want_order;
enum { PAIRS = 4096, ROUNDS = 3000 };
static _Alignas(256) volatile int reader_done;
static void *writer(void *unused) {
    (void)unused;
    if (want_order) thread_set_x86_64_compat(1);
    for (int r = 1; r <= ROUNDS; r++) {
        while (__atomic_load_n(&reader_done, __ATOMIC_ACQUIRE) != r - 1) {}
        __atomic_store_n(&round_no, r, __ATOMIC_RELEASE);
        for (int i = 0; i < PAIRS; i++) { pairs[(i * 1031) % PAIRS].a = (uint64_t)r; pairs[i].b = (uint64_t)r; }
    }
    return 0;
}
static uint64_t order_check(int on) {
    want_order = on; round_no = reader_done = 0;
    memset((void *)pairs, 0, PAIRS * sizeof *pairs);
    pthread_t t;
    if (on && thread_set_x86_64_compat(1)) return ~0ull;
    pthread_create(&t, 0, writer, 0);
    uint64_t wrong = 0;
    for (int r = 1; r <= ROUNDS; r++) {
        while (__atomic_load_n(&round_no, __ATOMIC_ACQUIRE) != r) {}
        for (int i = PAIRS - 1; i >= 0; i--) {
            uint64_t second = pairs[i].b, first = pairs[(i * 1031) % PAIRS].a;
            wrong += second == (uint64_t)r && first != (uint64_t)r;
        }
        __atomic_store_n(&reader_done, r, __ATOMIC_RELEASE);
    }
    pthread_join(t, 0);
    if (on) thread_set_x86_64_compat(0);
    return wrong;
}

// For more_inputs.py: a wrong result's whole memory, so that what differs can be looked at.
static void keep_wrong(uint64_t which, const char *build, const uint64_t x0[2], const bench_head *h) {
    const char *to = getenv("STEP0_WRONG");
    if (!to) return;
    char name[48] = {0};
    strncpy(name, build, sizeof name - 1);
    FILE *f = fopen(to, "ab");
    if (!f || !fwrite(&which, 8, 1, f) || !fwrite(name, sizeof name, 1, f) || !fwrite(x0, 16, 1, f)
        || !fwrite((void *)h->buffer, h->buffer_size, 1, f) || fclose(f)) STOP_LOUDLY("cannot write %s", to);
}

static void *bench(void *unused) {
    (void)unused;
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    const char *in = getenv("STEP0_CASES"), *to = getenv("STEP0_OUT"), *count = getenv("STEP0_SAMPLES");
    int samples = count ? atoi(count) : 200, fd = open(in ? in : "", O_RDONLY);
    struct stat st;
    if (fd < 0 || fstat(fd, &st) || !to) STOP_LOUDLY("needs STEP0_CASES and STEP0_OUT");
    const uint8_t *file = mmap(0, (size_t)st.st_size, PROT_READ, MAP_PRIVATE, fd, 0);
    FILE *out = fopen(to, "w");
    if (file == MAP_FAILED || !out) STOP_LOUDLY("cannot open files");
    const bench_head *h = (const void *)file;
    const bench_case *cases = (const void *)(h + 1);
    const uint8_t *fills = (const void *)(cases + h->cases), *image = fills + FILLS * h->buffer_size;
    place(h->image, h->image_size); place(h->buffer, h->buffer_size); place(h->stack, h->stack_size);
    memcpy((void *)h->image, image, h->image_size);
    int can = thread_set_x86_64_compat(1) == KERN_SUCCESS;
    if (can) thread_set_x86_64_compat(0);
    pairs = mmap(0, PAIRS * sizeof *pairs, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    fprintf(out, "#page_size,%d\n#switch_allowed,%d\n#out_of_order_switch_off,%llu\n", getpagesize(), can, order_check(0));
    if (can) fprintf(out, "#out_of_order_switch_on,%llu\n", order_check(1));
    fprintf(out, "case,build,sample,ns,calls\n");
    uint64_t *ns = calloc((size_t)samples * BUILDS, 8);
    for (int i = 0; i < 30; i++) clock_check();
    for (uint64_t n = 0; n < h->cases; n++) {
        const bench_case *k = &cases[n];
        int which = 0;  // the function tables follow the order in which functions first appear in the case file
        for (uint64_t m = 0; cases[m].rva != k->rva; m++) {
            uint64_t before = 0;
            while (cases[before].rva != cases[m].rva) before++;
            which += before == m;
        }
        for (int s = -5; s < samples; s++) {
            for (int b = 0; b < BUILDS; b++) {
                if (builds[b].order && !can) continue;
                uint64_t x0[2];
                memcpy((void *)h->buffer, fills + k->fill * h->buffer_size, h->buffer_size);
                intel_floats(builds[b].floats);
                if (builds[b].order) thread_set_x86_64_compat(1);
                uint64_t t = now();
                builds[b].run(h, k, which, k->calls, x0);
                t = now() - t;
                if (builds[b].order) thread_set_x86_64_compat(0);
                intel_floats(0);
                if (s >= 0) ns[s * BUILDS + b] = t;
                if (s == -5 || s == samples - 1) {
                    uint64_t got = digest((void *)h->buffer, h->buffer_size);
                    if (got != k->want_memory || x0[0] != k->want_x0 || x0[1] != k->want_x0_high) {
                        fprintf(out, "#WRONG,%s,%s,case %llu,memory %llx want %llx,xmm0 %llx:%llx want %llx:%llx\n", k->name, builds[b].name,
                                n, got, k->want_memory, x0[1], x0[0], k->want_x0_high, k->want_x0);
                        if (s >= 0) keep_wrong(n, builds[b].name, x0, h);
                    }
                    else if (s >= 0) fprintf(out, "#same,%s,%s\n", k->name, builds[b].name);
                }
            }
        }
        for (int s = 0; s < samples; s++)
            for (int b = 0; b < BUILDS; b++)
                if (ns[s * BUILDS + b]) fprintf(out, "%s,%s,%d,%llu,%llu\n", k->name, builds[b].name, s, ns[s * BUILDS + b], k->calls);
    }
    for (int s = 0; s < 50; s++) fprintf(out, "clock_check,arm64,%d,%llu,1000000\n", s, clock_check());
    if (memcmp((void *)(h->image + h->text), image + h->text, h->text_size)) fprintf(out, "#WRONG,image code changed\n");
    fprintf(out, "#done\n");
    fclose(out);
    return 0;
}
static int all(void) {
    pthread_t t;
    pthread_attr_t a;
    pthread_attr_init(&a);
    pthread_attr_setstacksize(&a, 8 << 20);
    pthread_attr_set_qos_class_np(&a, QOS_CLASS_USER_INTERACTIVE, 0);
    if (pthread_create(&t, &a, bench, 0)) return 1;
    return pthread_join(t, 0);
}
#ifdef AS_WINE_LIBRARY
static int32_t attach(void *args) { (void)args; return all(); }
static int32_t nothing(void *args) { (void)args; return 0; }
__attribute__((visibility("default"))) int32_t (*const __wine_unix_call_funcs[])(void *) = {attach, nothing, nothing, nothing, nothing};
#else
int main(void) { return all(); }
#endif
