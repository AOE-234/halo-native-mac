// Does a virtual CPU really follow Intel's memory order when the bit is on? Two threads, plain instructions only.
// MP: writer stores a then b; a reader that sees the new b must see the new a. Forbidden on Intel, allowed on Arm.
// SB: each side stores its own flag, then loads the other's. Both reading old IS allowed on Intel, so it must still appear.
#include "guest.h"
#include <pthread.h>
#include <pthread/qos.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
enum { PAIRS = 4096 };
typedef struct { _Alignas(256) volatile uint64_t a; _Alignas(256) volatile uint64_t b; } pair;
typedef struct { _Alignas(256) volatile uint64_t round; _Alignas(256) volatile uint64_t done; _Alignas(256) uint64_t wrong, rounds; pair p[PAIRS]; } arena;
static arena *A;
static int inside, intel, slow_core;
static void mp_write(void *x) { arena *s = x;
    for (uint64_t r = 1; r <= s->rounds; r++) {
        while (__atomic_load_n(&s->done, __ATOMIC_ACQUIRE) != r - 1) {}
        __atomic_store_n(&s->round, r, __ATOMIC_RELEASE);
        for (int i = 0; i < PAIRS; i++) { s->p[(i * 1031) % PAIRS].a = r; s->p[i].b = r; }
    } }
static void mp_read(void *x) { arena *s = x;
    for (uint64_t r = 1; r <= s->rounds; r++) {
        while (__atomic_load_n(&s->round, __ATOMIC_ACQUIRE) != r) {}
        for (int i = PAIRS - 1; i >= 0; i--) { uint64_t second = s->p[i].b, first = s->p[(i * 1031) % PAIRS].a; s->wrong += second == r && first != r; }
        __atomic_store_n(&s->done, r, __ATOMIC_RELEASE);
    } }
static uint64_t seen[2][PAIRS];
static void sb_side(arena *s, int me) {
    for (uint64_t r = 1; r <= s->rounds; r++) {
        if (me) { while (__atomic_load_n(&s->round, __ATOMIC_ACQUIRE) != r) {} }
        else { while (__atomic_load_n(&s->done, __ATOMIC_ACQUIRE) != r - 1) {} __atomic_store_n(&s->round, r, __ATOMIC_RELEASE); }
        for (int i = 0; i < PAIRS; i++) { if (me) { s->p[i].b = r; seen[1][i] = s->p[i].a; } else { s->p[i].a = r; seen[0][i] = s->p[i].b; } }
        if (me) __atomic_store_n(&s->done, r, __ATOMIC_RELEASE);
        else { while (__atomic_load_n(&s->done, __ATOMIC_ACQUIRE) != r) {} for (int i = 0; i < PAIRS; i++) s->wrong += seen[0][i] < r && seen[1][i] < r; }
    } }
static void sb_0(void *x) { sb_side(x, 0); }
static void sb_1(void *x) { sb_side(x, 1); }
static void go(guest_fn *f, int slow) {
    pthread_set_qos_class_self_np(slow ? QOS_CLASS_UTILITY : QOS_CLASS_USER_INTERACTIVE, 0);
    if (!inside) { f(A); return; }
    guest_cpu g; guest_cpu_open(&g); guest_order(&g, intel); guest_call(&g, f, A); guest_cpu_close(&g);
}
static guest_fn *other;
static void *second(void *x) { (void)x; go(other, slow_core); return 0; }
static guest_fn *mine;
static void *first(void *x) { (void)x; go(mine, 0); return 0; }
static uint64_t run(guest_fn *a, guest_fn *b, uint64_t rounds) {
    memset(A, 0, sizeof *A); A->rounds = rounds; mine = a; other = b;
    pthread_t t, u; pthread_create(&t, 0, second, 0); pthread_create(&u, 0, first, 0); pthread_join(t, 0); pthread_join(u, 0);
    return A->wrong;
}
static void leave_many(void *x) { for (int i = 0; i < 100000; i++) guest_leave(); (void)x; }
static void nothing(void *x) { (void)x; }
int main(int n, char **v) {
    uint64_t rounds = n > 1 ? strtoull(v[1], 0, 10) : 3000;
    uint64_t size = (sizeof *A + 16383) & ~16383ull;
    A = mmap(0, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    guest_start(); guest_share(A, size, 1);
    printf("ID_AA64ISAR0 %016llx (atomics field %llu: 2 = LSE, 3 = LSE128)\nID_AA64ISAR1 %016llx (ordered-load field %llu: 1 LRCPC, 2 LRCPC2, 3 LRCPC3)\n",
           guest_feature(0), guest_feature(0) >> 20 & 15, guest_feature(1), guest_feature(1) >> 20 & 15);
    static const struct { const char *name; int inside, intel; } how[] = {{"ordinary thread", 0, 0}, {"virtual CPU, bit off", 1, 0}, {"virtual CPU, bit ON", 1, 1}};
    for (int slow = 0; slow < 2; slow++) for (int h = 0; h < 3; h++) {
        inside = how[h].inside; intel = how[h].intel; slow_core = slow;
        uint64_t mp = run(mp_read, mp_write, rounds), sb = run(sb_0, sb_1, rounds / 4);
        printf("%-22s second thread %-15s MP reorderings (Intel forbids) %8llu of %llu   SB (Intel allows) %8llu of %llu\n", how[h].name,
               slow ? "low priority" : "high priority", mp, rounds * PAIRS, sb, rounds / 4 * PAIRS);
        fflush(stdout);
    }
    guest_cpu g; guest_cpu_open(&g);
    for (int on = 0; on < 2; on++) {
        guest_order(&g, on);
        uint64_t best = ~0ull, call = ~0ull;
        for (int i = 0; i < 20; i++) { uint64_t t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW); guest_call(&g, leave_many, 0); t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t; if (t < best) best = t; }
        for (int i = 0; i < 20000; i++) { uint64_t t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW); guest_call(&g, nothing, 0); t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t; if (t < call) call = t; }
        printf("bit %d: leaving to the host and back %.0f ns; starting a whole new call (6 registers set) %llu ns\n", on, (double)best / 1e5, call);
    }
    guest_cpu_close(&g);
    return 0;
}
