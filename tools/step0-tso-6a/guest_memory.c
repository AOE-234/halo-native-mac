// Big-memory costs on a virtual CPU: random cache misses (two layers of page tables) and streaming copies,
// then whether code there can flip the order bit itself, and what a frame of mixed work loses to leaving the VM.
#include "guest.h"
#include <pthread/qos.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
typedef struct { uint64_t *start[8], hops, ticks, bytes; char *from, *to; uint64_t seen; } job;
static uint64_t ticks(void) { uint64_t t; __asm__ volatile("isb\n mrs %0, cntvct_el0\n isb" : "=r"(t)); return t; }
static void chase(void *x) {
    job *j = x; uint64_t *p[8], t = ticks();
    for (int i = 0; i < 8; i++) p[i] = j->start[i];
    for (uint64_t n = 0; n < j->hops; n++) for (int i = 0; i < 8; i++) p[i] = (uint64_t *)*(volatile uint64_t *)p[i];
    j->ticks = ticks() - t; j->seen = (uint64_t)p[0] ^ (uint64_t)p[7];
}
static void copy(void *x) {
    job *j = x; uint64_t t = ticks();
    for (uint64_t o = 0; o < j->bytes; o += 64) __asm__ volatile("ldp q0,q1,[%0]\n ldp q2,q3,[%0,#32]\n stp q0,q1,[%1]\n stp q2,q3,[%1,#32]" : : "r"(j->from + o), "r"(j->to + o) : "v0", "v1", "v2", "v3", "memory");
    j->ticks = ticks() - t;
}
static void flip(void *x) {  // "GUEST_EL1=1 guest_memory flip": S3_0_C1_C0_1 is ACTLR_EL1, which only kernel mode may touch
    uint64_t t = ticks(), v;
    for (int i = 0; i < 1000; i++) __asm__ volatile("msr S3_0_C1_C0_1, %1\n isb\n msr S3_0_C1_C0_1, %2\n isb\n mrs %0, S3_0_C1_C0_1" : "=r"(v) : "r"(0ull), "r"(2ull));
    ((job *)x)->ticks = ticks() - t; ((job *)x)->seen = v;
}
// Writing small and reading back wide at once: a load that needs more bytes than the last store wrote.
#define STL(name, code) static void name(void *x) { job *j = x; char *p = j->from; uint64_t t = ticks(); \
    for (int i = 0; i < 100000; i++) { __asm__ volatile(code : : "r"(p) : "x9", "x10", "v0", "memory"); p = j->from + (i * 64 & 4095); } j->ticks = ticks() - t; }
STL(w4r4, "str w9,[%0]\n ldr w10,[%0]") STL(w8r4, "str x9,[%0]\n ldr w10,[%0]") STL(w16r8, "str q0,[%0]\n ldr x10,[%0,#8]")
STL(w4r8, "str w9,[%0]\n str w9,[%0,#4]\n ldr x10,[%0]") STL(w4r16, "str w9,[%0]\n str w9,[%0,#4]\n str w9,[%0,#8]\n str w9,[%0,#12]\n ldr q0,[%0]")
STL(w8r16, "str x9,[%0]\n str x9,[%0,#8]\n ldr q0,[%0]") STL(w8p16, "stp x9,x9,[%0]\n ldr q0,[%0]")
int main(int n, char **v) {
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    uint64_t freq, biggest = 512ull << 20;
    __asm__("mrs %0, cntfrq_el0" : "=r"(freq));
    char *m = mmap(0, biggest, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    job *j = mmap(0, 16384, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    guest_start(); guest_share(m, biggest, 1); guest_share(j, 16384, 1);
    guest_cpu g; guest_cpu_open(&g);
    static const char *how[] = {"ordinary thread", "virtual CPU, bit off", "virtual CPU, bit ON"};
    if (n > 1 && *v[1] == 'f') { guest_order(&g, 1); guest_call(&g, flip, j); printf("flip inside: %.1f ns per off+on, reads back %llx\n", (double)j->ticks * 1e9 / (double)freq / 1000, j->seen); return 0; }
    static const struct { const char *name; guest_fn *f; } wide[] = {{"write 4, read 4", w4r4}, {"write 8, read 4", w8r4}, {"write 16, read 8", w16r8},
        {"write 4+4, read 8", w4r8}, {"write 4x4, read 16", w4r16}, {"write 8+8, read 16", w8r16}, {"write pair of 8, read 16", w8p16}};
    j->from = m;
    for (unsigned w = 0; w < sizeof wide / sizeof *wide; w++) {
        printf("%-26s", wide[w].name);
        for (int h = 0; h < 3; h++) {
            uint64_t best = ~0ull;
            if (h) guest_order(&g, h == 2);
            for (int r = 0; r < 25; r++) { if (h) guest_call(&g, wide[w].f, j); else wide[w].f(j); if (j->ticks < best) best = j->ticks; }
            printf("  %s %6.2f ns", how[h], (double)best * 1e9 / (double)freq / 1e5);
        }
        puts("");
    }
    if (n > 1) return 0;
    for (int s = 0; s < 4; s++) {
        uint64_t bytes = (uint64_t[]){64 << 10, 4 << 20, 64 << 20, 512 << 20}[s], lines = bytes / 128, k = lines / 8, *all = (void *)m, x = 88172645463325252ull;
        uint32_t *o = malloc(lines * 4);
        for (uint64_t i = 0; i < lines; i++) o[i] = (uint32_t)i;
        for (uint64_t i = lines - 1; i; i--) { x ^= x << 13; x ^= x >> 7; x ^= x << 17; uint64_t q = x % (i + 1); uint32_t t = o[i]; o[i] = o[q]; o[q] = t; }
        for (uint64_t c = 0; c < 8; c++) { j->start[c] = &all[o[c * k] * 16ull]; for (uint64_t i = 0; i < k; i++) all[o[c * k + i] * 16ull] = (uint64_t)&all[o[c * k + (i + 1) % k] * 16ull]; }
        free(o); j->hops = 40000; j->bytes = bytes / 2; j->from = m; j->to = m + bytes / 2;
        for (int test = 0; test < 2; test++) for (int h = 0; h < 3; h++) {
            uint64_t best = ~0ull;
            if (h) guest_order(&g, h == 2);
            for (int r = 0; r < (test && s == 3 ? 5 : 25); r++) { if (h) guest_call(&g, test ? copy : chase, j); else (test ? copy : chase)(j); if (j->ticks < best) best = j->ticks; }
            double ns = (double)best * 1e9 / (double)freq;
            if (test) printf("%6llu KB  copy        %-22s %6.1f GB/s\n", bytes >> 10, how[h], (double)j->bytes / ns);
            else printf("%6llu KB  random load %-22s %6.2f ns\n", bytes >> 10, how[h], ns / (double)j->hops / 8);
        }
    }
    guest_cpu_close(&g);
    return 0;
}
