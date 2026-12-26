// Runs converted code on prepared inputs and writes down everything it changed. It judges nothing.
//   driver CASES RESULTS
// Exit 0: every case has a result. 2: could not run. 75: a fault was caught (also marked in the result).
#include GUEST_HEADER
#include <fcntl.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

typedef void unit(y0_ctx *);
extern unit *const hn_units[];
extern const uint64_t hn_addresses[];
extern const uint32_t hn_count;

enum { RETURNED, STOPPED, FAULT, ENDLESS };
typedef struct { uint64_t gpr[16], flags, mxcsr; uint8_t xmm[16][16], ymmh[16][16]; } state;
typedef struct { uint64_t address, size, variants; char file[1000]; } region_head;
typedef struct { uint32_t magic, regions, cases, seconds; uint64_t gs; } head;
typedef struct { uint32_t unit, pokes; uint32_t variant[8]; state s; } case_head;
typedef struct { uint64_t address, value; } word;
typedef struct { uint32_t status, words; char why[120]; state s; } result;
enum { CHUNK = 0x4000, MOST = 1024 }; // only the first 8 regions can have more than one content

static sigjmp_buf back;
static volatile sig_atomic_t running;
static char why[120];

static void set_float_mode(void) {
    uint64_t v;
    __asm__ volatile("mrs %0, fpcr" : "=r"(v));
    v = (v & ~0x7c80007ull) | 2; // AH on; FIZ, NEP, flush-to-zero, default-NaN and rounding as Intel starts
    __asm__ volatile("msr fpcr, %0\nisb" : : "r"(v));
    __asm__ volatile("mrs %0, fpcr" : "=r"(v));
    if (!(v & 2)) { fputs("This Mac has no FPCR.AH\n", stderr); exit(2); }
}

// Converted code calls this for anything it cannot do. It never comes back.
_Noreturn void hn_stop(const char *text, ...) {
    va_list l;
    va_start(l, text);
    vsnprintf(why, sizeof why, text, l);
    va_end(l);
    if (!running) { fprintf(stderr, "%s\n", why); _exit(70); }
    siglongjmp(back, 1 + STOPPED);
}

unit *hn_find(uint64_t address) {
    uint32_t lo = 0, hi = hn_count;
    while (lo < hi) { uint32_t m = (lo + hi) / 2; if (hn_addresses[m] < address) lo = m + 1; else hi = m; }
    if (lo == hn_count || hn_addresses[lo] != address) hn_stop("unknown call target %llx", address);
    return hn_units[lo];
}

static void caught(int s) {
    if (!running) { static const char m[] = "fault outside converted code\n"; write(2, m, sizeof m - 1); _exit(75); }
    snprintf(why, sizeof why, "%s", s == SIGALRM ? "does not finish" : strsignal(s));
    siglongjmp(back, 1 + (s == SIGALRM ? ENDLESS : FAULT));
}

static void need(int ok, const char *what) { if (!ok) { perror(what); exit(2); } }

static __attribute__((noinline)) int run(const case_head *c, y0_ctx *g, uint64_t gs, int seconds) {
    memset(g, 0, sizeof *g);
    memcpy(&g->rax, c->s.gpr, sizeof c->s.gpr);
    g->rflags = c->s.flags | 2; g->mxcsr = (uint32_t)c->s.mxcsr; g->gs_base = gs; g->fs_base = gs;
    memcpy(g->xmm, c->s.xmm, 256); memcpy(g->ymmh, c->s.ymmh, 256);
    struct itimerval t = {{0, 0}, {seconds, 0}}, off = {{0, 0}, {0, 0}};
    setitimer(ITIMER_REAL, &t, 0);
    set_float_mode();
    int r = sigsetjmp(back, 1);
    if (!r) { running = 1; hn_units[c->unit](g); }
    running = 0;
    setitimer(ITIMER_REAL, &off, 0);
    return r ? r - 1 : RETURNED;
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    stack_t alt = {.ss_sp = malloc(1 << 16), .ss_size = 1 << 16};
    sigaltstack(&alt, 0);
    struct sigaction a = {.sa_handler = caught, .sa_flags = SA_ONSTACK};
    int all[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP, SIGABRT, SIGFPE, SIGALRM};
    for (int i = 0; i < 7; i++) sigaction(all[i], &a, 0);

    int in = open(argv[1], O_RDONLY);
    struct stat st;
    need(in >= 0 && !fstat(in, &st), argv[1]);
    const uint8_t *p = mmap(0, st.st_size, PROT_READ, MAP_PRIVATE, in, 0), *end = p + st.st_size;
    need(p != MAP_FAILED, "mmap");
    FILE *out = fopen(argv[2], "wb");
    need(out != 0, argv[2]);
    head h;
    memcpy(&h, p, sizeof h); p += sizeof h;
    if (h.magic != 0x31434e48 || h.regions > MOST) { fputs("bad case file\n", stderr); return 2; }
    static struct { uint64_t address, size; const uint8_t *start, *first; uint32_t now; } r[MOST];
    for (uint32_t i = 0; i < h.regions; i++) {
        region_head e;
        memcpy(&e, p, sizeof e); p += sizeof e;
        r[i].address = e.address; r[i].size = e.size; r[i].now = 0;
        if (e.file[0]) {
            int f = open(e.file, O_RDONLY);
            struct stat s;
            need(f >= 0 && !fstat(f, &s) && (uint64_t)s.st_size == e.size, e.file);
            r[i].first = mmap(0, e.size, PROT_READ, MAP_PRIVATE, f, 0);
            need(r[i].first != MAP_FAILED, "mmap");
            close(f);
        } else { r[i].first = p; p += e.size * e.variants; }
        r[i].start = r[i].first;
        // Without MAP_FIXED, so that nothing of ours can be mapped over.
        void *at = mmap((void *)e.address, e.size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
        if (at != (void *)e.address) { fprintf(stderr, "address %llx is taken\n", e.address); return 2; }
        memcpy(at, r[i].first, e.size);
    }
    static word words[1 << 16];
    int faults = 0;
    for (uint32_t n = 0; n < h.cases; n++) {
        case_head c;
        if (p + sizeof c > end) { fputs("case file is cut off\n", stderr); return 2; }
        memcpy(&c, p, sizeof c); p += sizeof c;
        if (c.unit >= hn_count) return 2;
        for (uint32_t i = 0; i < h.regions && i < 8; i++)
            if (c.variant[i] != r[i].now) {
                r[i].now = c.variant[i]; r[i].start = r[i].first + r[i].now * r[i].size;
                memcpy((void *)r[i].address, r[i].start, r[i].size);
            }
        for (uint32_t i = 0; i < c.pokes; i++, p += 16) {
            word w; memcpy(&w, p, 16);
            memcpy((void *)w.address, &w.value, 8);
        }
        y0_ctx g;
        result o = {0};
        why[0] = 0;
        o.status = run(&c, &g, h.gs, h.seconds);
        faults += o.status == FAULT;
        memcpy(o.why, why, sizeof why);
        memcpy(o.s.gpr, &g.rax, sizeof o.s.gpr);
        o.s.flags = g.rflags; o.s.mxcsr = g.mxcsr;
        memcpy(o.s.xmm, g.xmm, 256); memcpy(o.s.ymmh, g.ymmh, 256);
        for (uint32_t i = 0; i < h.regions; i++)
            for (uint64_t k = 0; k < r[i].size; k += CHUNK) {
                uint8_t *now = (uint8_t *)r[i].address + k;
                const uint8_t *was = r[i].start + k;
                if (!memcmp(now, was, CHUNK)) continue;
                for (int j = 0; j < CHUNK; j += 8)
                    if (memcmp(now + j, was + j, 8)) {
                        if (o.words < sizeof words / sizeof *words) { words[o.words].address = r[i].address + k + j; memcpy(&words[o.words].value, now + j, 8); }
                        o.words++;
                    }
                memcpy(now, was, CHUNK);
            }
        if (o.words > sizeof words / sizeof *words) { o.words = 0; o.status = STOPPED; strcpy(o.why, "changed over 512 KB of memory"); }
        fwrite(&o, sizeof o, 1, out);
        fwrite(words, 16, o.words, out);
    }
    need(!fclose(out), argv[2]);
    return faults ? 75 : 0;
}
