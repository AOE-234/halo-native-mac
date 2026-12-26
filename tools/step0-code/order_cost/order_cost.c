// Cost of each way to order one load or store, in loops of 8 over a small buffer. Prints ns per access.
#include <pthread/qos.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static _Alignas(4096) uint8_t m[8192];
#define X8(f) f(0) f(16) f(32) f(48) f(64) f(80) f(96) f(112)
#define LOOP(name, body, ...) static void name(void) { uint8_t *p = m; for (int i = 0; i < 200000; i++) { \
    __asm__ volatile(body : "+r"(p) : "r"(m) : "x9", "x10", "x11", "v0", "v1", "v2", "cc", "memory"); p = m + ((i * 128) & 4095); } }
#define S_(x) #x
#define ldr(o) "ldr x9,[%0,#" S_(o) "]\n"
#define ldapur(o) "ldapur x9,[%0,#" S_(o) "]\n"
#define ldapur_check(o) "add x10,%0,#" S_(o) "\n tst x10,#7\n b.ne 9f\n ldapr x9,[x10]\n"
#define ldr_dmb(o) "ldr x9,[%0,#" S_(o) "]\n dmb ishld\n"
#define ldrq(o) "ldr q0,[%0,#" S_(o) "]\n"
#define ldrq_dmb(o) "ldr q0,[%0,#" S_(o) "]\n dmb ishld\n"
#define ldapur2(o) "ldapur x9,[%0,#" S_(o) "]\n ldapur x10,[%0,#(" S_(o) "+8)]\n fmov d0,x9\n mov v0.d[1],x10\n"
#define str(o) "str x9,[%0,#" S_(o) "]\n"
#define stlur(o) "stlur x9,[%0,#" S_(o) "]\n"
#define strq(o) "str q0,[%0,#" S_(o) "]\n"
#define dmb_strq(o) "dmb ish\n str q0,[%0,#" S_(o) "]\n"
#define stlur2(o) "fmov x9,d0\n mov x10,v0.d[1]\n stlur x9,[%0,#" S_(o) "]\n stlur x10,[%0,#(" S_(o) "+8)]\n"
#define dmbst_strq(o) "dmb ishst\n str q0,[%0,#" S_(o) "]\n"
#define dmbst_str(o) "dmb ishst\n str x9,[%0,#" S_(o) "]\n"
#define stlur_check(o) "add x10,%0,#" S_(o) "\n tst x10,#7\n b.ne 9f\n stlr x9,[x10]\n"
#define mix_dmb(o) "ldr x9,[%0,#" S_(o) "]\n dmb ishld\n dmb ishst\n str x9,[%0,#(" S_(o) "+8)]\n"
#define mixq_dmb(o) "ldr q0,[%0,#" S_(o) "]\n dmb ishld\n dmb ishst\n str q0,[%0,#(" S_(o) "+1024)]\n"
#define mixq_ord(o) "ldapur x9,[%0,#" S_(o) "]\n ldapur x10,[%0,#(" S_(o) "+8)]\n fmov d0,x9\n mov v0.d[1],x10\n fmov x9,d0\n mov x10,v0.d[1]\n add x11,%0,#1024\n stlur x9,[x11,#" S_(o) "]\n stlur x10,[x11,#(" S_(o) "+8)]\n"
#define mixq_half(o) "ldr q0,[%0,#" S_(o) "]\n dmb ishld\n fmov x9,d0\n mov x10,v0.d[1]\n add x11,%0,#1024\n stlur x9,[x11,#" S_(o) "]\n stlur x10,[x11,#(" S_(o) "+8)]\n"
#define mix(o) "ldr x9,[%0,#" S_(o) "]\n str x9,[%0,#(" S_(o) "+8)]\n"
#define mix_ordered(o) "ldapur x9,[%0,#" S_(o) "]\n stlur x9,[%0,#(" S_(o) "+8)]\n"
#define ALL(f) f(ldr) f(ldapur) f(ldapur_check) f(ldr_dmb) f(ldrq) f(ldapur2) f(ldrq_dmb) f(str) f(stlur) f(strq) f(stlur2) f(dmb_strq) f(mix) f(mix_ordered) f(dmbst_strq) f(dmbst_str) f(stlur_check) f(mix_dmb) f(mixq_dmb) f(mixq_ord) f(mixq_half)
#define DEF(n) LOOP(t_##n, X8(n) "9:\n")
ALL(DEF)
int main(void) {
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    static const struct { const char *n; void (*f)(void); } t[] = {
#define ROW(n) {#n, t_##n},
        ALL(ROW)};
    for (unsigned k = 0; k < sizeof t / sizeof *t; k++) {
        uint64_t best = ~0ull;
        for (int r = 0; r < 60; r++) { uint64_t a = clock_gettime_nsec_np(CLOCK_UPTIME_RAW); t[k].f(); a = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - a; if (a < best) best = a; }
        printf("%-14s %.3f ns\n", t[k].n, (double)best / 1.6e6);
    }
}
