// Does running one at a time give Intel's order with plain Arm loads and stores? Two threads, plain accesses only.
// The writer stores a[(i*1031)%N] and then b[i]; the reader looks at b first and then a. On Intel it can never see the
// second store without the first. Three ways: both free (the control, which must show breaks), handing over at a check in
// the loop, and stopping the other thread from outside. Also prints what a handover costs.
#include <mach/mach.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
extern uint32_t solo_wanted;
void solo_enter(void); void solo_enter_after(uint64_t ns); void solo_leave(void); void solo_give_way(void);
enum { N = 4096 };
static struct { _Alignas(256) volatile uint64_t a; _Alignas(256) volatile uint64_t b; } *p;
static volatile int stop, mode;  // 0 free, 1 check in the loop, 2 stopped from outside, 3 check in the loop and whole turns
static volatile uint64_t written;
static mach_port_t writer_port;
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static inline void look(void) { __asm__ volatile("ldr w16, [%0]\n cbz w16, 1f\n bl _solo_give_way\n1:" : : "r"(&solo_wanted) : "x16", "x17", "x30", "memory"); }
static void *writer(void *u) {
    (void)u;
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    writer_port = mach_thread_self();
    if (mode & 1) solo_enter();
    for (uint64_t r = 1; !stop; r++)
        for (int i = 0; i < N; i++) {
            p[(i * 1031) % N].a = r; p[i].b = r; written++;
            if (mode & 1) look();
        }
    if (mode & 1) solo_leave();
    return 0;
}
static int less(const void *a, const void *b) { uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b; return (x > y) - (x < y); }
static void run(int how, const char *name) {
    mode = how; stop = 0; written = 0; writer_port = 0;
    memset((void *)p, 0, N * sizeof *p);
    pthread_t t;
    pthread_create(&t, 0, writer, 0);
    while (!written) {}
    enum { ROUNDS = 20000 };
    static uint64_t in[ROUNDS], both[ROUNDS];
    uint64_t broken = 0, moved = 0, last = 0, begin = now();
    int rounds = 0;
    for (int k = 0; k < ROUNDS && now() - begin < 6000000000ull; k++, rounds++) {
        uint64_t t0 = now();
        if (how == 1) solo_enter_after(0); else if (how == 3) solo_enter();
        if (how == 2) {  // returns once the other thread is off its core; reading its state makes sure of that
            if (thread_suspend(writer_port)) { puts("cannot stop a thread"); _exit(3); }
            arm_thread_state64_t s; mach_msg_type_number_t n = ARM_THREAD_STATE64_COUNT;
            if (thread_get_state(writer_port, ARM_THREAD_STATE64, (thread_state_t)&s, &n)) { puts("cannot read its state"); _exit(3); }
        }
        uint64_t t1 = now();
        moved += written != last; last = written;
        for (int j = 0; j < 64; j++) {
            int i = (N - 1 - j - k * 64 % N + N) % N;
            uint64_t second = p[i].b, first = p[(i * 1031) % N].a;
            broken += first < second;
        }
        uint64_t t2 = now();
        if (how & 1) solo_leave();
        if (how == 2) thread_resume(writer_port);
        in[k] = t1 - t0; both[k] = now() - t0 - (t2 - t1);
        for (uint64_t w = now(); now() - w < 20000;) {}
    }
    stop = 1; pthread_join(t, 0);
    qsort(in, (size_t)rounds, 8, less); qsort(both, (size_t)rounds, 8, less);
    printf("%-22s looks %7d, writer had moved %6llu times, second store seen without the first: %llu\n", name, rounds * 64, moved, broken);
    if (how) printf("%-22s getting in: median %llu ns, p99 %llu ns; there and back: median %llu ns, p99 %llu ns\n", "", in[rounds / 2], in[rounds * 99 / 100], both[rounds / 2], both[rounds * 99 / 100]);
}
int main(void) {
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    p = aligned_alloc(16384, (N * sizeof *p + 16383) & ~(size_t)16383);
    run(0, "both free (control)"); run(1, "check, turn at once"); run(3, "check, whole turns"); run(2, "stopped from outside");
    // nobody waiting: what a thread pays to leave and come back around a call that may block
    uint64_t t = now();
    for (int i = 0; i < 1000000; i++) { solo_enter(); solo_leave(); }
    printf("leave and come back with nobody waiting: %.1f ns\n", (double)(now() - t) / 1e6);
    return 0;
}
