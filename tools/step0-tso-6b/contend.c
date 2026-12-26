// What does "one at a time" cost when several threads want to run game code at once?
//   1. 1 to 4 threads each run the same converted halo3.dll function without a pause, on their own memory and stack. Reported:
//      useful work done together, as a share of what one thread does alone (100% is the most that taking turns can give).
//   2. 2 to 4 threads each run a different mix of the 14 functions. 3. the same with one more thread in a wait loop that never ends.
//   4. a real wait loop of halo3.dll (0x18ca44) against a busy thread that sets its flag: how long until the waiter goes on?
//   5. a chain of 6 threads, each waiting for the one before with plain reads.
// Every batch's output is compared with what the same build gives on one thread, and that one with Job 1's expected answer.
// usage: STEP0_CASES=cases.bin contend       (under build-lock.zsh --exclusive)
#include "cases.h"
#include "y0ctx.h"
#include "y0eh.h"
#include "y0rt.h"
#define SOLO
#include "order2.h"
#include <fcntl.h>
#include <mach/mach.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#define STOP(...) do { fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); _exit(3); } while (0)
void y0_trap(y0_ctx *c, uint64_t va, const char *w) { (void)c; STOP("trap %llx %s", va, w); }
void y0_fault(y0_ctx *c, uint64_t va, uint32_t k) { (void)c; (void)k; STOP("fault %llx", va); }
void y0_dispatch(y0_ctx *c, uint64_t va) { (void)c; STOP("unknown code %llx", va); }
void y0_cpuid(y0_ctx *c) { (void)c; STOP("cpuid"); }
static __thread y0_eh_frame *top;
void y0_eh_enter(y0_eh_frame *f, y0_ctx *c, uint32_t a, uint32_t b) { f->c = c; f->start = a; f->end = b; f->entry_rsp = c->rsp; f->resume = 0; f->prev = top; top = f; }
void y0_eh_leave(y0_eh_frame *f) { top = f->prev; }
uint64_t y0_rdtsc(y0_ctx *c) { (void)c; STOP("rdtsc"); }
void y0_set_mxcsr(y0_ctx *c) { (void)c; STOP("mxcsr"); }
void solo_better_run(const bench_head *, const bench_case *, int, uint64_t, uint64_t[2]);
void real_wait(y0_ctx *);  // wait.c: 0x18ca28, converted by gen.py
void solo_enter(void); void solo_leave(void); void solo_yield(void);
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static void place(uint64_t at, uint64_t n) {
    extern kern_return_t mach_vm_allocate(vm_map_t, uint64_t *, uint64_t, int);
    if (mach_vm_allocate(mach_task_self(), &at, n, VM_FLAGS_FIXED)) STOP("cannot place memory at %llx", at);
}
enum { MOST = 4, CASES = 14, PAGE = 4096 };
static const uint64_t APART = 0x100000000ull;
static uint64_t cases_n;
static struct one { bench_head h; bench_case k; uint8_t *fill, *want; uint32_t *pages; uint32_t page_n; uint64_t calls, x[2]; double alone; int which; } jobs[MOST][CASES];
static volatile int stop;
static uint64_t wrong, checked;
static void start_thread(void) {
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    uint64_t v; __asm__ volatile("mrs %0, fpcr" : "=r"(v)); v |= 2; __asm__ volatile("msr fpcr, %0\nisb" : : "r"(v));
}
static void batch(struct one *j, uint64_t *bad) {  // puts back what the last one changed, runs, compares
    uint8_t *at = (uint8_t *)j->h.buffer;
    for (uint32_t i = 0; i < j->page_n; i++) memcpy(at + j->pages[i] * PAGE, j->fill + j->pages[i] * PAGE, PAGE);
    uint64_t x[2];
    solo_better_run(&j->h, &j->k, j->which, j->calls, x);
    int ok = x[0] == j->x[0] && x[1] == j->x[1];
    for (uint32_t i = 0; i < j->page_n; i++) ok &= !memcmp(at + j->pages[i] * PAGE, j->want + j->pages[i] * PAGE, PAGE);
    *bad += !ok;
}
static void prepare(struct one *j) { memcpy((void *)j->h.buffer, j->fill, j->h.buffer_size); }
static uint64_t shifted(uint64_t v, const bench_head *h, uint64_t by) {
    return v - h->buffer < h->buffer_size || v - h->stack < h->stack_size ? v + by : v;
}
static struct { _Alignas(128) uint64_t batches[CASES], bad; } done[MOST];
static int same, extra_waiter, ready, go_on;
static volatile uint32_t never;
static void *work(void *u) {
    int me = (int)(intptr_t)u, n = same >= 0 ? same : me * 5 % CASES;
    start_thread();
    uint64_t seen[CASES] = {0}, bad = 0;
    for (int c = 0; c < CASES; c++) if (same < 0 || c == same) { solo_enter(); prepare(&jobs[me][c]); solo_leave(); }
    __atomic_add_fetch(&ready, 1, __ATOMIC_SEQ_CST);
    while (!__atomic_load_n(&go_on, __ATOMIC_ACQUIRE)) usleep(50);
    solo_enter();
    while (!stop) {
        if (same < 0) { n = (n + 1) % CASES; prepare(&jobs[me][n]); }
        for (int r = same < 0 ? 20 : 1; r-- && !stop;) { batch(&jobs[me][n], &bad); seen[n]++; }
    }
    solo_leave();
    memcpy(done[me].batches, seen, sizeof seen); done[me].bad = bad;
    return 0;
}
static void *wait_for_ever(void *u) { (void)u; start_thread(); solo_enter(); while (!never) WAIT_AGAIN; solo_leave(); return 0; }
static double together(int threads, int what, int ms, double *least) {
    pthread_t t[MOST], w;
    same = what; stop = 0; never = 0; ready = go_on = 0; memset(done, 0, sizeof done);
    if (extra_waiter) pthread_create(&w, 0, wait_for_ever, 0);
    for (intptr_t i = 0; i < threads; i++) pthread_create(&t[i], 0, work, (void *)i);
    while (__atomic_load_n(&ready, __ATOMIC_ACQUIRE) != threads) usleep(50);
    __atomic_store_n(&go_on, 1, __ATOMIC_RELEASE);
    uint64_t b = now();
    usleep((useconds_t)ms * 1000); stop = 1;
    for (int i = 0; i < threads; i++) pthread_join(t[i], 0);
    double took = (double)(now() - b), useful = 0; *least = 1e30;
    never = 1; if (extra_waiter) pthread_join(w, 0);
    for (int i = 0; i < threads; i++) {
        double mine = 0;
        for (int c = 0; c < CASES; c++) { mine += (double)done[i].batches[c] * jobs[0][c].alone; checked += done[i].batches[c]; }
        useful += mine; wrong += done[i].bad; if (mine < *least) *least = mine;
    }
    *least = useful > 0 ? *least * threads / useful : 1;
    return useful / took;
}
static int up_d(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }
// One to four threads in turn, again and again, so that a slow moment of the Mac hits all of them. Medians; share: the least of all.
enum { AGAIN = 9 };
static void compare(int what, int ms, double got[MOST + 1], double share[MOST + 1]) {
    double v[MOST + 1][AGAIN], least;
    for (int n = 1; n <= MOST; n++) share[n] = 1;
    for (int r = 0; r < AGAIN; r++) for (int n = 1; n <= MOST; n++) { v[n][r] = together(n, what, ms, &least); if (least < share[n]) share[n] = least; }
    for (int n = 1; n <= MOST; n++) { qsort(v[n], AGAIN, sizeof(double), up_d); got[n] = v[n][AGAIN / 2]; }
}
static int up(const void *a, const void *b) { uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b; return (x > y) - (x < y); }
static void spread(const char *what, uint64_t *v, int n) {
    qsort(v, (size_t)n, 8, up);
    printf("%s: median %.1f us, p95 %.1f, most %.1f (%d times)\n", what, (double)v[n / 2] / 1e3, (double)v[n * 95 / 100] / 1e3, (double)v[n - 1] / 1e3, n);
}
// 4. the real loop
enum { WAITS = 600 };
static uint64_t image, set_at, back_at[WAITS]; static volatile uint32_t round_n, finished;
static uint32_t *spun, *go_in; static uint8_t *armed;
static void *real_waiter(void *u) {
    (void)u; start_thread();
    static _Alignas(16) uint8_t stack[65536]; y0_ctx c = {0};
    for (uint32_t r = 0; r < WAITS; r++) {
        while (round_n != r + 1) usleep(20);
        solo_enter();
        c.rsp = (uint64_t)stack + 60000; *(uint64_t *)c.rsp = RETURN_TO;
        real_wait(&c);  // comes back only when the busy thread has set the flag
        back_at[r] = now() - set_at;
        solo_leave(); finished = r + 1;
    }
    return 0;
}
static void real_loop(int others) {
    pthread_t t, o[2]; uint64_t bad = 0; struct one *j = &jobs[0][1];
    round_n = finished = 0; same = 1; stop = 0; prepare(j);
    for (intptr_t i = 0; i < others; i++) pthread_create(&o[i], 0, work, (void *)(i + 1));
    __atomic_store_n(&go_on, 1, __ATOMIC_RELEASE);
    pthread_create(&t, 0, real_waiter, 0);
    start_thread();
    for (uint32_t r = 0; r < WAITS; r++) {
        solo_enter(); *armed = 1; *go_in = 1; *spun = 0; solo_leave();
        round_n = r + 1;
        solo_enter();
        for (uint64_t e = now() + 150000 + r % 7 * 30000; now() < e;) batch(j, &bad);  // the waiter comes in and spins meanwhile
        if (finished == r + 1) STOP("the wait loop ended before its flag was set");
        set_at = now(); *spun = 1;
        while (finished != r + 1) batch(j, &bad);  // goes on working: only the turn's length lets the waiter in
        solo_leave();
    }
    pthread_join(t, 0); stop = 1; for (int i = 0; i < others; i++) pthread_join(o[i], 0);
    wrong += bad; char s[120];
    snprintf(s, sizeof s, "halo3.dll's own wait loop, %d busy thread%s: goes on after", others + 1, others ? "s" : ""); spread(s, back_at, WAITS);
}
// 5. the chain
static uint32_t flag, at_once;
static void *link_of_chain(void *u) {
    start_thread(); solo_enter();
    while (flag != (uint32_t)(intptr_t)u) { LOOP_HEAD; if (at_once) WAIT_AGAIN; }
    flag++; solo_leave(); return 0;
}
static void chain(int yields) {
    enum { TIMES = 300 }; static uint64_t v[TIMES]; at_once = (uint32_t)yields; uint32_t ended = 0;
    for (int r = 0; r < TIMES; r++) {
        flag = 0; pthread_t t[6]; uint64_t b = now();
        for (intptr_t i = 5; i >= 0; i--) pthread_create(&t[i], 0, link_of_chain, (void *)i);
        for (int i = 0; i < 6; i++) pthread_join(t[i], 0);
        v[r] = now() - b; ended += flag;
    }
    printf("%u of %d waits ended; ", ended, TIMES * 6);
    spread(yields ? "chain of 6, wait loops hand over at once" : "chain of 6, wait loops not recognised", v, TIMES);
}
int main(void) {
    const char *in = getenv("STEP0_CASES"); int fd = open(in ? in : "", O_RDONLY); struct stat st;
    if (fd < 0 || fstat(fd, &st)) STOP("needs STEP0_CASES");
    const uint8_t *file = mmap(0, (size_t)st.st_size, PROT_READ, MAP_PRIVATE, fd, 0); if (file == MAP_FAILED) STOP("cannot read the cases");
    const bench_head *h = (const void *)file; const bench_case *k = (const void *)(h + 1); const uint8_t *fills = (const void *)(k + h->cases);
    place(h->image, h->image_size); memcpy((void *)h->image, fills + FILLS * h->buffer_size, h->image_size); image = h->image;
    setvbuf(stdout, 0, _IOLBF, 0); start_thread();
    for (int i = 0; i < MOST; i++) { place(h->buffer + APART * (uint64_t)i, h->buffer_size); place(h->stack + APART * (uint64_t)i, h->stack_size); }
    for (uint64_t n = 0; n < h->cases; n++) {  // the first case of each function
        int seen = 0; for (uint64_t m = 0; m < n; m++) seen |= k[m].rva == k[n].rva;
        if (seen) continue;
        if (cases_n == CASES) STOP("more functions than expected");
        for (int i = 0; i < MOST; i++) {
            struct one *j = &jobs[i][cases_n]; uint64_t by = APART * (uint64_t)i;
            j->h = *h; j->h.buffer += by; j->h.stack += by; j->h.sp += by; j->k = k[n]; j->which = (int)cases_n; j->calls = k[n].calls;
            for (int a = 0; a < 4; a++) j->k.arg[a] = shifted(j->k.arg[a], h, by);
            j->fill = malloc(h->buffer_size); j->want = malloc(h->buffer_size); j->pages = malloc(h->buffer_size / PAGE * 4);
            memcpy(j->fill, fills + k[n].fill * h->buffer_size, h->buffer_size);
            for (uint64_t *q = (uint64_t *)j->fill, *e = q + h->buffer_size / 8; q < e; q++) *q = shifted(*q, h, by);
            prepare(j); solo_enter(); solo_better_run(&j->h, &j->k, j->which, j->calls, j->x); solo_leave();
            memcpy(j->want, (void *)j->h.buffer, h->buffer_size);
            if (!i && (digest((void *)h->buffer, h->buffer_size) != k[n].want_memory || j->x[0] != k[n].want_x0 || j->x[1] != k[n].want_x0_high)) STOP("%s: not Job 1's answer", k[n].name);
            for (uint32_t p = 0; p < h->buffer_size / PAGE; p++) if (memcmp(j->fill + p * PAGE, j->want + p * PAGE, PAGE)) j->pages[j->page_n++] = p;
        }
        cases_n++;
    }
    if (cases_n != CASES) STOP("%llu functions, not %d", cases_n, CASES);
    printf("%-18s %8s  2 threads  3 threads  4 threads  (least share of any thread, against an equal one)\n", "useful work done", "batch us");
    double sum[MOST + 1] = {0}, low = 1e9, got[MOST + 1], share[MOST + 1], base = 0;
    for (int c = 0; c < CASES; c++) jobs[0][c].alone = 1;
    for (int c = 0; c < CASES; c++) {
        compare(c, 25, got, share);
        jobs[0][c].k.unused = (float)(1 / got[1]);
        printf("%-18s %8.1f", jobs[0][c].k.name, 1 / got[1] / 1e3);
        for (int n = 2; n <= MOST; n++) { double w = 100 * got[n] / got[1]; sum[n] += w; if (w < low) low = w; printf("  %5.1f%%   ", w); }
        printf(" (%.2f %.2f %.2f)\n", share[2], share[3], share[4]);
    }
    printf("%-18s %8s  %5.1f%%     %5.1f%%     %5.1f%%   lowest %.1f%%\n", "mean", "", sum[2] / CASES, sum[3] / CASES, sum[4] / CASES, low);
    for (int c = 0; c < CASES; c++) jobs[0][c].alone = jobs[0][c].k.unused;
    for (extra_waiter = 0; extra_waiter < 2; extra_waiter++) {
        compare(-1, 60, got, share);
        if (!extra_waiter) base = got[1];
        printf("a mix of all 14%s:", extra_waiter ? ", and one more thread in a wait loop" : "");
        for (int n = 1 + !extra_waiter; n <= MOST; n++) printf(" %d threads %.1f%% (%.2f)", n, 100 * got[n] / base, share[n]);
        puts("");
    }
    extra_waiter = 0;
    armed = (uint8_t *)(image + 0x18ca36 + 0x209ed9b); go_in = (uint32_t *)(image + 0x18ca42 + 0x209eee6); spun = (uint32_t *)(image + 0x18ca4a + 0x209eee2);
    real_loop(0); real_loop(1); real_loop(2);
    chain(1); chain(0);
    uint64_t t = now(); for (int i = 0; i < 1000000; i++) { solo_enter(); solo_leave(); }
    printf("leave and come back with nobody waiting: %.1f ns\n", (double)(now() - t) / 1e6);
    printf("batches checked %llu, wrong %llu\n", checked, wrong);
    return wrong != 0;
}
