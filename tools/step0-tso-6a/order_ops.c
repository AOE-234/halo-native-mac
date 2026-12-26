// What each way of ordering memory costs on this chip. Prints ns and clock cycles per memory access.
// Cycles come from a chain of 1-cycle adds timed next to each row. Buffers: 4 KB (first cache) unless named.
#include <pthread/qos.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static _Alignas(16384) uint8_t m[32768];
static _Alignas(128) uint64_t mine[16];
#define X2(f, o) f(o) f(o + 16)
#define X4(f, o) X2(f, o) X2(f, o + 32)
#define X8(f, o) X4(f, o) X4(f, o + 64)
#define S_(x) #x
#define S(x) S_(x)
#define A(o) "[%0,#(" S(o) ")]"
#define B(o) "[%0,#(" S(o) "+8)]"
#define T(o) "[%2,#(" S(o) ")]"   /* a second buffer */
#define T8(o) "[%2,#(" S(o) "+8)]"
#define LD "dmb ishld\n"
#define ST "dmb ishst\n"
#define FULL "dmb ish\n"
#define ldr(o) "ldr x9," A(o) "\n"
#define ldrq(o) "ldr q0," A(o) "\n"
#define ldp(o) "ldp x9,x10," A(o) "\n"
#define ldapr(o) "ldapur x9," A(o) "\n"
#define ldar(o) "add x11,%0,#(" S(o) ")\n ldar x9,[x11]\n"
#define ldapr2(o) "ldapur x9," A(o) "\n ldapur x10," B(o) "\n fmov d0,x9\n mov v0.d[1],x10\n"
#define reread(o) "ldr q0," A(o) "\n ldapur x9," A(o) "\n ldapur x10," B(o) "\n"
#define str(o) "str x12," A(o) "\n"
#define strq(o) "str q1," A(o) "\n"
#define stp(o) "stp x12,x12," A(o) "\n"
#define stlr(o) "stlur x12," A(o) "\n"
#define stlr2(o) "fmov x9,d1\n mov x10,v1.d[1]\n stlur x9," A(o) "\n stlur x10," B(o) "\n"
#define swpal(o) "add x11,%0,#(" S(o) ")\n swpal x12,x9,[x11]\n"
#define fence_swpal(o) "swpal xzr,x9,[%3]\n str q1," A(o) "\n"
#define ld_b1(o) ldr(o) LD
#define ldq_b1(o) ldrq(o) LD
#define st_b1(o) ST str(o)
#define stq_b1(o) ST strq(o)
#define stq_full(o) FULL strq(o)
#define copy(o) ldr(o) "str x9," T(o) "\n"
#define copy_ord(o) ldapr(o) "stlur x9," T(o) "\n"
#define copyq(o) ldrq(o) "str q0," T(o) "\n"
#define copyq_ord(o) ldapr2(o) "fmov x9,d0\n mov x10,v0.d[1]\n stlur x9," T(o) "\n stlur x10," T8(o) "\n"
#define copyq_gpr(o) "ldapur x9," A(o) "\n ldapur x10," B(o) "\n stlur x9," T(o) "\n stlur x10," T8(o) "\n"
#define copyq_best(o) ldrq(o) LD "fmov x9,d0\n mov x10,v0.d[1]\n stlur x9," T(o) "\n stlur x10," T8(o) "\n"
#define copyq_dmb(o) ldrq(o) LD ST "str q0," T(o) "\n"
#define put4(o) "str q0," T(o) "\n"
// name, code for 8 accesses, accesses counted, sound?
#define ROWS(R) \
 R(ldr, X8(ldr,0), 8, "none") R(ldr_q, X8(ldrq,0), 8, "none") R(ldp_x, X8(ldp,0), 8, "none") \
 R(ldapr, X8(ldapr,0), 8, "yes") R(ldar, X8(ldar,0), 8, "yes, stronger") R(ldr_dmbld_each, X8(ld_b1,0), 8, "yes") \
 R(ldr_dmbld_per_2, X2(ldr,0) LD X2(ldr,32) LD X2(ldr,64) LD X2(ldr,96) LD, 8, "NO between the 2") \
 R(ldr_dmbld_per_4, X4(ldr,0) LD X4(ldr,64) LD, 8, "NO within the 4") R(ldr_dmbld_per_8, X8(ldr,0) LD, 8, "NO within the 8") \
 R(ldr_dmbld_per_16, X8(ldr,0) X8(ldr,128) LD, 16, "NO within the 16") \
 R(ldrq_as_2_ldapr, X8(ldapr2,0), 8, "yes") R(ldrq_dmbld_each, X8(ldq_b1,0), 8, "yes") R(ldrq_reread_ldapr, X8(reread,0), 8, "yes (argued)") \
 R(ldrq_dmbld_per_4, X4(ldrq,0) LD X4(ldrq,64) LD, 8, "NO within the 4") \
 R(str, X8(str,0), 8, "none") R(str_q, X8(strq,0), 8, "none") R(stp_x, X8(stp,0), 8, "none") \
 R(stlr, X8(stlr,0), 8, "yes") R(dmbst_str_each, X8(st_b1,0), 8, "with ordered loads") \
 R(dmbst_str_per_2, ST X2(str,0) ST X2(str,32) ST X2(str,64) ST X2(str,96), 8, "NO between the 2") \
 R(dmbst_str_per_4, ST X4(str,0) ST X4(str,64), 8, "NO within the 4") R(dmbst_str_per_8, ST X8(str,0), 8, "NO within the 8") \
 R(dmbst_str_per_16, ST X8(str,0) X8(str,128), 16, "NO within the 16") \
 R(strq_as_2_stlr, X8(stlr2,0), 8, "yes") R(dmbst_strq_each, X8(stq_b1,0), 8, "with ordered loads") R(dmb_strq_each, X8(stq_full,0), 8, "yes, stronger") \
 R(swpal_as_store, X8(swpal,0), 8, "yes, stronger") R(swpal_fence_strq, X8(fence_swpal,0), 8, "yes, stronger") \
 R(copy8_plain, X8(copy,0), 8, "none") R(copy8_ldapr_stlr, X8(copy_ord,0), 8, "yes") \
 R(copy16_plain, X8(copyq,0), 8, "none") R(copy16_job1, X8(copyq_ord,0), 8, "yes") R(copy16_in_integer_regs, X8(copyq_gpr,0), 8, "yes") \
 R(copy16_dmbld_stlr, X8(copyq_best,0), 8, "yes") R(copy16_dmbld_dmbst, X8(copyq_dmb,0), 8, "yes") \
 R(load4q_store4q_one_dmb, X4(ldrq,0) LD ST X4(put4,0) X4(ldrq,64) LD ST X4(put4,64), 8, "NO within the 4s")
#define DEF(n, code, c, s) static void t_##n(void) { uint8_t *p = m; for (int i = 0; i < 40000; i++) { \
    __asm__ volatile(code : "+r"(p) : "r"(m), "r"(p + 16384), "r"(mine) : "x9", "x10", "x11", "x12", "v0", "v1", "memory"); p = m + (i * 256 & 4095 & ~255); } }
#undef ldr
#define ldr(o) "ldr x9," A(o) "\n"
ROWS(DEF)
static double cycle(void) { uint64_t x = 0, t = now(); for (int i = 0; i < 20000; i++) __asm__ volatile("add %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\nadd %0,%0,#1\n" : "+r"(x)); return (double)(now() - t) / 160000; }
static int up(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }
static void show(const char *name, void (*f)(void), double per, const char *sound) {
    enum { N = 101 }; double v[N], c = 1e9;
    for (int r = 0; r < N; r++) { double k = cycle(); if (k < c) c = k; uint64_t t = now(); f(); v[r] = (double)(now() - t) / per; }
    qsort(v, N, sizeof *v, up);
    printf("%-26s %8.3f %8.3f %8.2f   %s\n", name, v[0], v[N / 2], v[N / 2] / c, sound);
}
// Bigger memory: 8 independent chains of random hops, so cache misses can overlap if the ordering lets them.
static uint64_t **ring; static uint64_t hops;
#define CHASE(n, ins) static void n(void) { uint64_t *a = ring[0], *b = ring[1], *c = ring[2], *d = ring[3], *e = ring[4], *f = ring[5], *g = ring[6], *h = ring[7]; \
    for (uint64_t i = 0; i < hops; i++) __asm__ volatile(ins(0) ins(1) ins(2) ins(3) ins(4) ins(5) ins(6) ins(7) : "+r"(a), "+r"(b), "+r"(c), "+r"(d), "+r"(e), "+r"(f), "+r"(g), "+r"(h) : : "memory"); }
#define P(k) "ldr %" #k ",[%" #k "]\n"
#define Q(k) "ldapr %" #k ",[%" #k "]\n"
#define D(k) "ldr %" #k ",[%" #k "]\n dmb ishld\n"
CHASE(chase_plain, P) CHASE(chase_ldapr, Q) CHASE(chase_dmb, D)
static void big(uint64_t bytes) {
    uint64_t lines = bytes / 128, n = lines / 8, *all = mmap(0, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0), *start[8];
    uint32_t *order = malloc(lines * 4); uint64_t s = 88172645463325252ull;
    for (uint64_t i = 0; i < lines; i++) order[i] = (uint32_t)i;
    for (uint64_t i = lines - 1; i; i--) { s ^= s << 13; s ^= s >> 7; s ^= s << 17; uint64_t j = s % (i + 1); uint32_t t = order[i]; order[i] = order[j]; order[j] = t; }
    for (int k = 0; k < 8; k++) { start[k] = &all[order[(uint64_t)k * n] * 16ull]; for (uint64_t i = 0; i < n; i++) all[order[(uint64_t)k * n + i] * 16ull] = (uint64_t)&all[order[(uint64_t)k * n + (i + 1) % n] * 16ull]; }
    ring = start; hops = 20000; char name[64];
    snprintf(name, sizeof name, "8 random chains %lluKB ldr", bytes >> 10); show(name, chase_plain, (double)hops * 8, "none");
    snprintf(name, sizeof name, "              %lluKB ldapr", bytes >> 10); show(name, chase_ldapr, (double)hops * 8, "yes");
    snprintf(name, sizeof name, "              %lluKB +dmbld", bytes >> 10); show(name, chase_dmb, (double)hops * 8, "yes");
    munmap(all, bytes); free(order);
}
int main(void) {
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    printf("%-26s %8s %8s %8s   %s\n", "per access", "best ns", "median", "cycles", "keeps Intel order?");
#define ROW(n, code, c, s) show(#n, t_##n, 40000. * c, s);
    ROWS(ROW)
    big(64 << 10); big(4 << 20); big(256 << 20);
}
