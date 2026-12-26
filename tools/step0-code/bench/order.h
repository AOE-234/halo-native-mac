// How converted code touches shared memory. Y0_LDP/Y0_STP (proven-private stack, constants) are always plain.
#include "y0ctx.h"
#include "y0rt.h"
#define NONE __attribute__((preserve_none))  // most arguments in registers, none kept for the caller
#define CHECK_RETURN(c, slot, ra) do { if (__builtin_expect(Y0_LDP(uint64_t, (slot)) != (ra), 0)) y0_trap((c), (ra), "return address modified by callee"); } while (0)
#ifdef ORDER_SWITCH  // plain instructions the compiler may not reorder or drop: right only with the chip's Intel order on
#undef Y0_LD
#undef Y0_ST
typedef uint32x4_t any16 __attribute__((aligned(1)));
typedef uint64_t any8 __attribute__((aligned(1)));
typedef uint32_t any4 __attribute__((aligned(1)));
typedef uint16_t any2 __attribute__((aligned(1)));
#define VLD(U) { U t_ = *(const volatile U *)a_; memcpy(&v_, &t_, sizeof(U) == sizeof v_ ? sizeof v_ : 0); }
#define VST(U) { U t_ = (U){0}; memcpy(&t_, &v_, sizeof(U) == sizeof v_ ? sizeof v_ : 0); *(volatile U *)a_ = t_; }
#define BY_SIZE(OP, T) if (sizeof(T) == 16) OP(any16) else if (sizeof(T) == 8) OP(any8) else if (sizeof(T) == 4) OP(any4) else if (sizeof(T) == 2) OP(any2) else OP(uint8_t)
#define Y0_LD(T, a) ({ T v_; uint64_t a_ = (a); BY_SIZE(VLD, T) v_; })
#define Y0_ST(T, a, x) do { T v_ = (x); uint64_t a_ = (a); BY_SIZE(VST, T) } while (0)
#endif
#ifdef ORDER_SOFTWARE
// Intel's order in software: ordered loads (LDAPR) and stores (STLR). This chip takes them at any address as long as
// they stay inside a 16-byte block (FEAT_LSE2). Intel promises whole pieces of at most 8 bytes, so a vector goes as
// two 8-byte pieces, or 4+8+4 when it is only 4-byte aligned. Anything else uses barriers.
#undef Y0_LD
#undef Y0_ST
#define ALD(T, a) __atomic_load_n((const T *)(a), __ATOMIC_ACQUIRE)
#define AST(T, a, v) __atomic_store_n((T *)(a), (v), __ATOMIC_RELEASE)
static __attribute__((noinline, preserve_most)) void odd_load(void *to, uint64_t a, unsigned n) {
    __builtin_memcpy(to, (const void *)a, n); __atomic_thread_fence(__ATOMIC_ACQUIRE); }
static __attribute__((noinline, preserve_most)) void odd_store(uint64_t a, const void *from, unsigned n) {
    __atomic_thread_fence(__ATOMIC_RELEASE); __builtin_memcpy((void *)a, from, n); }
Y0I y0_xmm load16(uint64_t a) {
    y0_xmm v;
    if (__builtin_expect(!(a & 7), 1)) return y0_xq(vcombine_u64(vcreate_u64(ALD(uint64_t, a)), vcreate_u64(ALD(uint64_t, a + 8))));
    if (__builtin_expect(!(a & 3), 1)) {
        uint32_t p = ALD(uint32_t, a); uint64_t q = ALD(uint64_t, a + 4); uint32_t r = ALD(uint32_t, a + 12);
        return y0_xq(vcombine_u64(vcreate_u64(p | q << 32), vcreate_u64(q >> 32 | (uint64_t)r << 32)));
    }
    odd_load(&v, a, 16);
    return v;
}
Y0I void store16(uint64_t a, y0_xmm x) {
    uint64_t lo = vgetq_lane_u64(y0_vq(x), 0), hi = vgetq_lane_u64(y0_vq(x), 1);
    if (__builtin_expect(!(a & 7), 1)) { AST(uint64_t, a, lo); AST(uint64_t, a + 8, hi); }
    else if (__builtin_expect(!(a & 3), 1)) { AST(uint32_t, a, (uint32_t)lo); AST(uint64_t, a + 4, lo >> 32 | hi << 32); AST(uint32_t, a + 12, (uint32_t)(hi >> 32)); }
    else odd_store(a, &x, 16);
}
#define INSIDE(a, n) __builtin_expect(((a) & 15) <= 16 - (n), 1)
#define Y0_LD(T, at) ({ T v_; uint64_t a_ = (at); \
    if (sizeof(T) == 16) { y0_xmm t_ = load16(a_); memcpy(&v_, &t_, sizeof v_); } \
    else if (sizeof(T) == 1) { uint8_t t_ = ALD(uint8_t, a_); memcpy(&v_, &t_, sizeof(T) == 1 ? 1 : 0); } \
    else if (sizeof(T) <= 8 && INSIDE(a_, sizeof(T))) { \
        if (sizeof(T) == 2) { uint16_t t_ = ALD(uint16_t, a_); memcpy(&v_, &t_, sizeof(T) == 2 ? 2 : 0); } \
        else if (sizeof(T) == 4) { uint32_t t_ = ALD(uint32_t, a_); memcpy(&v_, &t_, sizeof(T) == 4 ? 4 : 0); } \
        else { uint64_t t_ = ALD(uint64_t, a_); memcpy(&v_, &t_, sizeof(T) == 8 ? 8 : 0); } \
    } else odd_load(&v_, a_, sizeof v_); v_; })
#define Y0_ST(T, at, x) do { T v_ = (x); uint64_t a_ = (at); \
    if (sizeof(T) == 16) { y0_xmm t_; memcpy(&t_, &v_, sizeof(T) == 16 ? 16 : 0); store16(a_, t_); } \
    else if (sizeof(T) == 1) { uint8_t t_ = 0; memcpy(&t_, &v_, 1); AST(uint8_t, a_, t_); } \
    else if (sizeof(T) <= 8 && INSIDE(a_, sizeof(T))) { \
        if (sizeof(T) == 2) { uint16_t t_ = 0; memcpy(&t_, &v_, sizeof(T) == 2 ? 2 : 0); AST(uint16_t, a_, t_); } \
        else if (sizeof(T) == 4) { uint32_t t_ = 0; memcpy(&t_, &v_, sizeof(T) == 4 ? 4 : 0); AST(uint32_t, a_, t_); } \
        else { uint64_t t_ = 0; memcpy(&t_, &v_, sizeof(T) == 8 ? 8 : 0); AST(uint64_t, a_, t_); } \
    } else odd_store(a_, &v_, sizeof v_); } while (0)
#endif
#ifdef WHOLE_VECTORS  // a private 16-byte value moves in one instruction; as a structure, clang split it in two halves
#undef Y0_LDP
#undef Y0_STP
#define Y0_LDP(T, at) ({ T v_; uint64_t p_ = (at); \
    if (sizeof(T) == 16) { uint32x4_t t_ = vld1q_u32((const uint32_t *)p_); memcpy(&v_, &t_, sizeof v_); } else memcpy(&v_, (const void *)p_, sizeof v_); v_; })
#define Y0_STP(T, at, x) do { T v_ = (x); uint64_t p_ = (at); \
    if (sizeof(T) == 16) { uint32x4_t t_; memcpy(&t_, &v_, sizeof(T) == 16 ? 16 : 0); vst1q_u32((uint32_t *)p_, t_); } else memcpy((void *)p_, &v_, sizeof v_); } while (0)
#if !defined ORDER_SWITCH && !defined ORDER_SOFTWARE
#undef Y0_LD
#undef Y0_ST
#define Y0_LD Y0_LDP
#define Y0_ST Y0_STP
#endif
#endif
#ifdef VECTORS_UNORDERED  // the shortcut today's translator takes when it orders memory in software: not proven safe
#define Y0_LDV(T, a) Y0_LDP(T, a)
#define Y0_STV(T, a, x) Y0_STP(T, a, x)
#else
#define Y0_LDV(T, a) Y0_LD(T, a)
#define Y0_STV(T, a, x) Y0_ST(T, a, x)
#endif
#ifdef NAN_BY_CHIP
// The chip's own rule for "not a number" results instead of decanter's check after every operation.
#define CHIP1(name, type, un, back, expr) Y0I type name(type ua, type ub) { __auto_type a = un(ua); __auto_type b = un(ub); return back(expr); }
CHIP1(chip_add32, uint32_t, y0_f32, y0_u32, a + b)
CHIP1(chip_sub32, uint32_t, y0_f32, y0_u32, a - b)
CHIP1(chip_mul32, uint32_t, y0_f32, y0_u32, a * b)
CHIP1(chip_div32, uint32_t, y0_f32, y0_u32, a / b)
CHIP1(chip_add64, uint64_t, y0_f64, y0_u64, a + b)
CHIP1(chip_sub64, uint64_t, y0_f64, y0_u64, a - b)
CHIP1(chip_mul64, uint64_t, y0_f64, y0_u64, a * b)
CHIP1(chip_div64, uint64_t, y0_f64, y0_u64, a / b)
#define CHIP4(name, vop) Y0I y0_xmm name(y0_xmm a, y0_xmm b) { return y0_xd(vreinterpretq_u32_f32(vop(y0_vf(a), y0_vf(b)))); }
#define CHIP2(name, vop) Y0I y0_xmm name(y0_xmm a, y0_xmm b) { return y0_xq(vreinterpretq_u64_f64(vop(y0_vg(a), y0_vg(b)))); }
CHIP4(chip_addps, vaddq_f32) CHIP4(chip_subps, vsubq_f32) CHIP4(chip_mulps, vmulq_f32) CHIP4(chip_divps, vdivq_f32)
CHIP2(chip_addpd, vaddq_f64) CHIP2(chip_subpd, vsubq_f64) CHIP2(chip_mulpd, vmulq_f64) CHIP2(chip_divpd, vdivq_f64)
Y0I uint32_t chip_sqrt32(uint32_t a) { return y0_u32(__builtin_sqrtf(y0_f32(a))); }
Y0I y0_xmm chip_sqrtps(y0_xmm a) { return y0_xd(vreinterpretq_u32_f32(vsqrtq_f32(y0_vf(a)))); }
#define y0_add32 chip_add32
#define y0_sub32 chip_sub32
#define y0_mul32 chip_mul32
#define y0_div32 chip_div32
#define y0_add64 chip_add64
#define y0_sub64 chip_sub64
#define y0_mul64 chip_mul64
#define y0_div64 chip_div64
#define y0_addps chip_addps
#define y0_subps chip_subps
#define y0_mulps chip_mulps
#define y0_divps chip_divps
#define y0_addpd chip_addpd
#define y0_subpd chip_subpd
#define y0_mulpd chip_mulpd
#define y0_divpd chip_divpd
#define y0_sqrt32 chip_sqrt32
#define y0_sqrtps chip_sqrtps
#endif
