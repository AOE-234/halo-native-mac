// Job 6b's way for converted code to touch memory. Builds on Job 1's order.h, which must be included first.
//
//   ORDER2_ACCESS   Intel's order on every shared access, without help from the chip's switch:
//                   loads LDAPUR, stores STLUR, 16-byte loads LDR+DMB ISHLD, 16-byte stores two STLUR.
//                   An access that crosses a 16-byte line takes barriers instead (in line, so no register is lost).
//   ORDER2_NO_CHECK the same, leaving out the line test. An access that crosses then stops at an alignment fault, which
//                   a program must answer with the barrier form. Only for functions seen never to cross in these cases.
//   SOLO            no order between accesses at all: only one thread may run game code at a time, and it gives way at
//                   loop heads and function entries when another has waited long enough, and at once in a wait loop. The handover orders everything (see solo.c).
#pragma once
#define Y0_LDC Y0_LDP
typedef uint64_t __attribute__((aligned(1), may_alias)) o2_u64;
typedef uint32_t __attribute__((aligned(1), may_alias)) o2_u32;
typedef uint16_t __attribute__((aligned(1), may_alias)) o2_u16;
typedef uint32x4_t __attribute__((aligned(1), may_alias)) o2_v;

#if defined ORDER2_ACCESS
#undef Y0_LD
#undef Y0_ST
#undef Y0_LDV
#undef Y0_STV
// O2_CHECK is set before every function by gen.py: O2_CROSSES for one seen to cross a line in Job 1's cases, else O2_NEVER.
#ifdef ORDER2_COUNT  // counts crossings instead of trusting that there are none
extern uint64_t o2_crossings[2];
#define O2_CROSSED(check) (o2_crossings[check]++, 0)
#define O2_NEVER 0
#elif defined ORDER2_NO_CHECK
#define O2_CROSSED(check) 0
#define O2_NEVER 0
#else
#define O2_CROSSED(check) 0
#define O2_NEVER 1
#endif
#define O2_CROSSES 1
#ifdef ORDER2_COUNT
#define O2_TEST(check, ok) (__builtin_expect((ok), 1) || O2_CROSSED(check))
#else
#define O2_TEST(check, ok) (!(check) || __builtin_expect((ok), 1))
#endif
#define O2_INSIDE(check, a, n) O2_TEST(check, ((a) & 15) <= 16 - (n))
#define O2_EIGHT(check, a) O2_TEST(check, !((a) & 7))
#ifdef ORDER2_LOAD_BARRIER  // a plain load and a barrier, right at any address
#define O2_PLAIN_LOAD 1
#else
#define O2_PLAIN_LOAD 0
#endif
#define O2_LOAD(name, T, U) Y0I T name(int check, uint64_t a) { \
    if (!O2_PLAIN_LOAD && O2_INSIDE(check, a, sizeof(T))) return __atomic_load_n((const T *)a, __ATOMIC_ACQUIRE); \
    T v = *(const volatile U *)a; __atomic_thread_fence(__ATOMIC_ACQUIRE); return v; }
#define O2_STORE(name, T, U) Y0I void name(int check, uint64_t a, T v) { \
    if (O2_INSIDE(check, a, sizeof(T))) { __atomic_store_n((T *)a, v, __ATOMIC_RELEASE); return; } \
    __atomic_thread_fence(__ATOMIC_RELEASE); *(volatile U *)a = v; }
O2_LOAD(o2_ld8, uint8_t, uint8_t) O2_LOAD(o2_ld16, uint16_t, o2_u16) O2_LOAD(o2_ld32, uint32_t, o2_u32) O2_LOAD(o2_ld64, uint64_t, o2_u64)
O2_STORE(o2_st8, uint8_t, uint8_t) O2_STORE(o2_st16, uint16_t, o2_u16) O2_STORE(o2_st32, uint32_t, o2_u32) O2_STORE(o2_st64, uint64_t, o2_u64)
// A 16-byte load has two safe forms: LDR+DMB ISHLD, or two LDAPUR put together. Which is faster depends on the function,
// so gen.py sets O2_VLOAD before each one (measured): O2_AS_BARRIER or O2_AS_HALVES.
#ifdef ORDER2_VLOAD_HALVES
#define O2_AS_BARRIER 1
#else
#define O2_AS_BARRIER 0
#endif
#ifdef ORDER2_TUNED
#define O2_AS_HALVES 1
#else
#define O2_AS_HALVES O2_AS_BARRIER
#endif
Y0I uint32x4_t o2_ld128(int check, int halves, uint64_t a) {
    if (halves && O2_EIGHT(check, a)) { uint64_t lo = __atomic_load_n((const uint64_t *)a, __ATOMIC_ACQUIRE), hi = __atomic_load_n((const uint64_t *)(a + 8), __ATOMIC_ACQUIRE);
        return vreinterpretq_u32_u64(vcombine_u64(vcreate_u64(lo), vcreate_u64(hi))); }
    uint32x4_t v = *(const volatile o2_v *)a; __atomic_thread_fence(__ATOMIC_ACQUIRE); return v;
}
Y0I void o2_st128(int check, uint64_t a, uint32x4_t v) {
    if (O2_EIGHT(check, a)) { __atomic_store_n((uint64_t *)a, vgetq_lane_u64(vreinterpretq_u64_u32(v), 0), __ATOMIC_RELEASE);
        __atomic_store_n((uint64_t *)(a + 8), vgetq_lane_u64(vreinterpretq_u64_u32(v), 1), __ATOMIC_RELEASE); return; }
    __atomic_thread_fence(__ATOMIC_RELEASE); *(volatile o2_v *)a = v;
}
#define O2_IS(T, n) (sizeof(T) == (n))
#define Y0_LD(T, at) ({ T v_; uint64_t a_ = (at); \
    if (O2_IS(T, 16)) { uint32x4_t t_ = o2_ld128(O2_CHECK, O2_VLOAD, a_); memcpy(&v_, &t_, sizeof v_); } \
    else if (O2_IS(T, 8)) { uint64_t t_ = o2_ld64(O2_CHECK, a_); memcpy(&v_, &t_, O2_IS(T, 8) ? 8 : 0); } \
    else if (O2_IS(T, 4)) { uint32_t t_ = o2_ld32(O2_CHECK, a_); memcpy(&v_, &t_, O2_IS(T, 4) ? 4 : 0); } \
    else if (O2_IS(T, 2)) { uint16_t t_ = o2_ld16(O2_CHECK, a_); memcpy(&v_, &t_, O2_IS(T, 2) ? 2 : 0); } \
    else { uint8_t t_ = o2_ld8(O2_CHECK, a_); memcpy(&v_, &t_, O2_IS(T, 1) ? 1 : 0); } v_; })
#define Y0_ST(T, at, x) do { T v_ = (x); uint64_t a_ = (at); \
    if (O2_IS(T, 16)) { uint32x4_t t_ = vdupq_n_u32(0); memcpy(&t_, &v_, O2_IS(T, 16) ? 16 : 0); o2_st128(O2_CHECK, a_, t_); } \
    else if (O2_IS(T, 8)) { uint64_t t_ = 0; memcpy(&t_, &v_, O2_IS(T, 8) ? 8 : 0); o2_st64(O2_CHECK, a_, t_); } \
    else if (O2_IS(T, 4)) { uint32_t t_ = 0; memcpy(&t_, &v_, O2_IS(T, 4) ? 4 : 0); o2_st32(O2_CHECK, a_, t_); } \
    else if (O2_IS(T, 2)) { uint16_t t_ = 0; memcpy(&t_, &v_, O2_IS(T, 2) ? 2 : 0); o2_st16(O2_CHECK, a_, t_); } \
    else { uint8_t t_ = 0; memcpy(&t_, &v_, O2_IS(T, 1) ? 1 : 0); o2_st8(O2_CHECK, a_, t_); } } while (0)
#define Y0_LDV Y0_LD
#define Y0_STV Y0_ST
#endif

// --- a private frame in local variables. F: the function calls nothing. W: it does, so stores also go to the real stack,
//     where a called function finds its stack arguments. Offsets are known when compiling, so no test is left.
enum { FRAME_BELOW = 1536, FRAME_ABOVE = 40 };  // above: return address and the 32 bytes Windows gives a function to use
#define FRAME_BEGIN const uint64_t frame_at = _g_rsp - FRAME_BELOW; _Alignas(16) uint8_t frame[FRAME_BELOW + FRAME_ABOVE]
#define FRAME_HAS(T, a) ((a) - frame_at <= FRAME_BELOW + FRAME_ABOVE - sizeof(T))
#define Y0_LDF(T, at) ({ T v_; uint64_t f_ = (at); if (FRAME_HAS(T, f_)) memcpy(&v_, frame + (f_ - frame_at), sizeof v_); else memcpy(&v_, (const void *)f_, sizeof v_); v_; })
#define Y0_STF(T, at, x) do { T w_ = (x); uint64_t f_ = (at); if (FRAME_HAS(T, f_)) memcpy(frame + (f_ - frame_at), &w_, sizeof w_); else memcpy((void *)f_, &w_, sizeof w_); } while (0)
#define Y0_LDW Y0_LDF
#define Y0_STW(T, at, x) do { T w_ = (x); uint64_t f_ = (at); if (FRAME_HAS(T, f_)) memcpy(frame + (f_ - frame_at), &w_, sizeof w_); memcpy((void *)f_, &w_, sizeof w_); } while (0)
#define CHECK_FRAME(c, slot, ra) do { if (__builtin_expect(Y0_LDF(uint64_t, (slot)) != (ra), 0)) y0_trap((c), (ra), "return address modified by callee"); } while (0)

// --- giving way ---
#ifdef SOLO
extern uint32_t solo_wanted, solo_waiting;  // the turn has lasted long enough and another thread wants it; another thread waits
void solo_give_way(void);    // both keep every register (assembly in solo.c)
void solo_wait_again(void);
#define LOOK_AT(word, call) ({ __label__ slow_; __asm__ goto("ldr w16, [%0]\n cbnz w16, %l1" : : "r"(&word) : "x16", "memory" : slow_); \
    if (0) { slow_: __attribute__((cold)); __asm__ volatile("bl _" #call : : : "x16", "x17", "x30", "memory"); } (void)0; })
#define LOOP_HEAD LOOK_AT(solo_wanted, solo_give_way)
#define FUNCTION_HEAD LOOP_HEAD
#define WAIT_AGAIN LOOK_AT(solo_waiting, solo_wait_again)  // on the way back in a loop that only waits for another thread (waits.py)
#else
#define LOOP_HEAD ((void)0)
#define FUNCTION_HEAD ((void)0)
#define WAIT_AGAIN ((void)0)
#endif
#ifndef CALLEE
#define CALLEE
#endif

// --- the same results as decanter's helpers, in fewer instructions ---
#ifdef FEWER
Y0I uint64_t few_f32to64(uint32_t u) { return y0_u64((double)y0_f32(u)); }  // the chip keeps a NaN's sign and top bits, as Intel does
Y0I uint32_t few_f64to32(uint64_t u) { return y0_u32((float)y0_f64(u)); }
#define y0_f32to64 few_f32to64
#define y0_f64to32 few_f64to32
Y0I int few_fcmp32(uint32_t ua, uint32_t ub, int pred) {
    float a = y0_f32(ua), b = y0_f32(ub);
    switch (pred & 15) {
    case 0: return a == b; case 1: return a < b; case 2: return a <= b; case 3: return __builtin_isunordered(a, b);
    case 4: return a != b; case 5: return !(a < b); case 6: return !(a <= b); case 7: return !__builtin_isunordered(a, b);
    case 8: return !__builtin_islessgreater(a, b); case 9: return !(a >= b); case 10: return !(a > b); case 11: return 0;
    case 12: return __builtin_islessgreater(a, b); case 13: return a >= b; case 14: return a > b; default: return 1;
    }
}
#define y0_fcmp32 few_fcmp32
Y0I uint32_t few_movmskps(y0_xmm x) {
    uint64_t lo = vgetq_lane_u64(y0_vq(x), 0), hi = vgetq_lane_u64(y0_vq(x), 1);
    return (uint32_t)((lo >> 31 & 1) | (lo >> 62 & 2) | (hi >> 29 & 4) | (hi >> 60 & 8));
}
#define y0_movmskps few_movmskps
#endif
