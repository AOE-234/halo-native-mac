// "One at a time": at most one thread runs game code. Handing over orders everything before it ahead of everything after it,
// so plain Arm loads and stores inside are as good as Intel's: only one thread ever makes them.
//
// A turn lasts at least TURN while others wait, or two busy threads would only hand over all the time. Then a waiter sets
// solo_wanted, which the thread inside looks at in every loop and at every function entry. A thread that only waits for
// another one (solo_yield) hands over at once, and asks for the turn back sooner: after LOOK_AGAIN, then twice that, and so on.
// First come, first served. Native code that writes memory the game reads must take the turn as well.
#include <os/os_sync_wait_on_address.h>
#include <pthread.h>
#include <stdint.h>
#include <time.h>
#ifndef TURN
#define TURN 100000u  // nanoseconds
#endif
#define LOOK_AGAIN 10000u
#define SPIN 5000u  // a waiter whose turn is near stays awake this long: waking a sleeping thread costs about as much
#define SAME_WAIT 3000u
_Alignas(128) uint32_t solo_wanted;   // the thread inside should hand over
_Alignas(128) uint32_t solo_waiting;  // somebody waits, whether or not the turn has lasted long enough
struct waiter { _Alignas(128) uint32_t go, asleep; struct waiter *next; };
static _Thread_local struct waiter me;
static _Thread_local uint64_t last_look, looks;
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;  // guards everything below
static struct waiter *first, *last;
static int inside;  // when nobody is inside, nobody waits: leaving passes the turn straight on
static uint64_t began;
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static int my_turn(uint64_t spin) {
    for (uint64_t end = now() + spin;;) {
        if (__atomic_load_n(&me.go, __ATOMIC_ACQUIRE)) return 1;
        if (now() >= end) return 0;
        __asm__ volatile("isb");
    }
}
// Waits for the turn. The thread inside is left alone until its turn has lasted for so many nanoseconds.
void solo_enter_after(uint64_t patience) {
    pthread_mutex_lock(&gate);
    if (!inside) { inside = 1; began = now(); pthread_mutex_unlock(&gate); return; }
    me.go = me.asleep = 0; me.next = 0;
    if (last) last->next = &me; else first = &me;
    last = &me;
    __atomic_store_n(&solo_waiting, 1, __ATOMIC_RELAXED);
    uint64_t due = began + patience;
    pthread_mutex_unlock(&gate);
    for (uint64_t spin = SPIN;; spin = SPIN) {
        uint64_t t = now(), nap = TURN;
        if (t < due) {
            if (due - t < spin) spin = due - t;
            if (my_turn(spin)) return;
            t = now();
            nap = t < due ? due - t : 0;
        } else {
            pthread_mutex_lock(&gate);
            due = began + patience;
            int over = due <= now();
            if (over) __atomic_store_n(&solo_wanted, 1, __ATOMIC_RELAXED);
            pthread_mutex_unlock(&gate);
            if (!over) continue;
            if (my_turn(SPIN)) return;
        }
        if (nap) {
            __atomic_store_n(&me.asleep, 1, __ATOMIC_SEQ_CST);
            os_sync_wait_on_address_with_timeout(&me.go, 0, 4, OS_SYNC_WAIT_ON_ADDRESS_NONE, OS_CLOCK_MACH_ABSOLUTE_TIME, nap);
            __atomic_store_n(&me.asleep, 0, __ATOMIC_RELAXED);
        }
        if (my_turn(0)) return;
    }
}
void solo_enter(void) { solo_enter_after(TURN); }
void solo_leave(void) {
    pthread_mutex_lock(&gate);
    struct waiter *next = first;
    if (next) {
        first = next->next;
        if (!first) { last = 0; __atomic_store_n(&solo_waiting, 0, __ATOMIC_RELAXED); }
        began = now();
    } else inside = 0;
    __atomic_store_n(&solo_wanted, 0, __ATOMIC_RELAXED);
    pthread_mutex_unlock(&gate);
    if (next) {
        __atomic_store_n(&next->go, 1, __ATOMIC_SEQ_CST);  // from here on the other thread runs
        if (__atomic_load_n(&next->asleep, __ATOMIC_SEQ_CST)) os_sync_wake_by_address_any(&next->go, 4, OS_SYNC_WAKE_BY_ADDRESS_NONE);
    }
}
__attribute__((used)) void solo_swap(void) { solo_leave(); solo_enter(); }
// For a thread inside that cannot go on until another one has done something: wait loops, SwitchToThread, Sleep(0).
__attribute__((used)) void solo_yield(void) {
    if (!__atomic_load_n(&solo_waiting, __ATOMIC_RELAXED)) return;
    looks = now() - last_look < SAME_WAIT ? looks + 1 : 0;
    uint64_t patience = looks < 4 ? LOOK_AGAIN << looks : TURN;
    solo_leave(); solo_enter_after(patience < TURN ? patience : TURN);
    last_look = now();
}
// Called from the middle of converted code: keeps every register but x16, x17 and x30.
#define KEEPS_REGISTERS(name, does) __asm__(".text\n.globl _" name "\n.p2align 2\n_" name ":\n" \
        "stp x29, x30, [sp, #-16]!\nmov x29, sp\nsub sp, sp, #672\n" \
        "stp x0, x1, [sp]\nstp x2, x3, [sp, #16]\nstp x4, x5, [sp, #32]\nstp x6, x7, [sp, #48]\nstp x8, x9, [sp, #64]\n" \
        "stp x10, x11, [sp, #80]\nstp x12, x13, [sp, #96]\nstp x14, x15, [sp, #112]\nmrs x0, nzcv\nstr x0, [sp, #128]\n" \
        "add x1, sp, #144\n" \
        "stp q0, q1, [x1]\nstp q2, q3, [x1, #32]\nstp q4, q5, [x1, #64]\nstp q6, q7, [x1, #96]\nstp q8, q9, [x1, #128]\nstp q10, q11, [x1, #160]\n" \
        "stp q12, q13, [x1, #192]\nstp q14, q15, [x1, #224]\nstp q16, q17, [x1, #256]\nstp q18, q19, [x1, #288]\nstp q20, q21, [x1, #320]\nstp q22, q23, [x1, #352]\n" \
        "stp q24, q25, [x1, #384]\nstp q26, q27, [x1, #416]\nstp q28, q29, [x1, #448]\nstp q30, q31, [x1, #480]\n" \
        "bl _" does "\nadd x1, sp, #144\n" \
        "ldp q0, q1, [x1]\nldp q2, q3, [x1, #32]\nldp q4, q5, [x1, #64]\nldp q6, q7, [x1, #96]\nldp q8, q9, [x1, #128]\nldp q10, q11, [x1, #160]\n" \
        "ldp q12, q13, [x1, #192]\nldp q14, q15, [x1, #224]\nldp q16, q17, [x1, #256]\nldp q18, q19, [x1, #288]\nldp q20, q21, [x1, #320]\nldp q22, q23, [x1, #352]\n" \
        "ldp q24, q25, [x1, #384]\nldp q26, q27, [x1, #416]\nldp q28, q29, [x1, #448]\nldp q30, q31, [x1, #480]\n" \
        "ldr x0, [sp, #128]\nmsr nzcv, x0\nldp x0, x1, [sp]\nldp x2, x3, [sp, #16]\nldp x4, x5, [sp, #32]\nldp x6, x7, [sp, #48]\nldp x8, x9, [sp, #64]\n" \
        "ldp x10, x11, [sp, #80]\nldp x12, x13, [sp, #96]\nldp x14, x15, [sp, #112]\nmov sp, x29\nldp x29, x30, [sp], #16\nret\n")
KEEPS_REGISTERS("solo_give_way", "solo_swap");
KEEPS_REGISTERS("solo_wait_again", "solo_yield");
