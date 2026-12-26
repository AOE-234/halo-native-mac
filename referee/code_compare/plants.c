// Converted code written by hand, once right and with one planted bug at a time. test_l1_l2.py runs it.
// P(name, right, wrong) is a planted bug: "wrong" is used when that name is chosen, "right" otherwise.
// The comment above each function is the original instruction, or a whole function when it is marked L2.
#include "guest.h"
#include "plants.h" // made by the test: one number per name
#include <arm_neon.h>
#include <math.h>
#include <stdlib.h>
typedef uint8_t u8; typedef uint16_t u16; typedef uint32_t u32; typedef uint64_t u64; typedef int64_t i64; typedef int32_t i32; typedef unsigned __int128 u128; typedef __int128 i128;
enum { CF = 1, PF = 4, AF = 16, ZF = 64, SF = 128, DF = 1024, OF = 2048, ALL = CF | PF | AF | ZF | SF | OF };
static int plant;
__attribute__((constructor)) static void choose(void) { const char *s = getenv("PLANT"); plant = s ? atoi(s) : 0; }
#define P(name, right, wrong) (plant == PLANT_##name ? (wrong) : (right))
#define ON(name) (plant == PLANT_##name)
#define MAY(name) (plant == PLANT_##name) // no bug: a whole function may do this, and L2 has to let it pass
#define UNIT(name) void name(y0_ctx *c)
#define RET c->rsp += 8
// A snippet that uses the stack pointer is wrapped: mov r11, rsp; lea rsp, [rsp-0x1000]; ...; xchg r11, rsp
#define LOWER c->r11 = c->rsp; c->rsp -= 0x1000
#define UPPER { u64 t_ = c->r11; c->r11 = c->rsp; c->rsp = t_; } RET
#define LD(t, a) ({ t v_; memcpy(&v_, (void *)(u64)(a), sizeof v_); v_; })
#define ST(t, a, v) do { t v_ = (t)(v); memcpy((void *)(u64)(a), &v_, sizeof v_); } while (0)
#define W32(r, v) c->r = (u32)(v)
#define W16(r, v) c->r = (c->r & ~0xffffull) | (u16)(v)
#define W8(r, v) c->r = (c->r & ~0xffull) | (u8)(v)
_Noreturn void hn_stop(const char *text, ...);
void (*hn_find(u64 address))(y0_ctx *);

static u64 mask(int bits) { return bits == 64 ? ~0ull : (1ull << bits) - 1; }
static u64 szp(u64 r, int bits) { r &= mask(bits); return (r ? 0 : ZF) | (r >> (bits - 1) & 1 ? SF : 0) | (__builtin_parityll(r & 255) ? 0 : PF); }
static void flags(y0_ctx *c, u64 which, u64 v) { c->rflags = (c->rflags & ~which) | (v & which); }
static u64 add(y0_ctx *c, u64 a, u64 b, int in, int bits) {
    a &= mask(bits); b &= mask(bits);
    u128 w = (u128)a + b + in; u64 r = (u64)w & mask(bits);
    flags(c, ALL, szp(r, bits) | ((u64)(w >> bits) & 1) | ((a ^ b ^ r) & AF) | (((a ^ r) & (b ^ r)) >> (bits - 1) & 1 ? OF : 0));
    return r;
}
static u64 sub(y0_ctx *c, u64 a, u64 b, int in, int bits) {
    a &= mask(bits); b &= mask(bits);
    u64 r = (a - b - in) & mask(bits);
    flags(c, ALL, szp(r, bits) | ((u128)a < (u128)b + in) | ((a ^ b ^ r) & AF) | (((a ^ b) & (a ^ r)) >> (bits - 1) & 1 ? OF : 0));
    return r;
}
static u64 logic(y0_ctx *c, u64 r, int bits) { flags(c, ALL, szp(r, bits)); return r & mask(bits); }
static int below(y0_ctx *c) { return c->rflags & CF; }
static int less(y0_ctx *c) { return !(c->rflags & SF) != !(c->rflags & OF); }
static int zero(y0_ctx *c) { return !!(c->rflags & ZF); }

// --- arithmetic and its flags
// add rax, rsi
UNIT(f_add64) { u64 a = c->rax, b = c->rsi, r = add(c, a, b, 0, 64);
    if (ON(add_carry_never)) c->rflags &= ~CF;
    if (ON(add_carry_as_signed)) flags(c, CF, (i64)r < (i64)a);
    if (ON(add_overflow_as_carry)) flags(c, OF, below(c) ? OF : 0);
    if (ON(add_adjust_missing)) c->rflags &= ~AF;
    if (ON(add_parity_of_whole_result)) flags(c, PF, __builtin_parityll(r) ? 0 : PF);
    if (ON(add_parity_inverted)) c->rflags ^= PF;
    if (ON(add_zero_from_low_half)) flags(c, ZF, (u32)r ? 0 : ZF);
    if (ON(add_sign_from_bit_31)) flags(c, SF, r >> 31 & 1 ? SF : 0);
    c->rax = r; RET; }
// add eax, esi
UNIT(f_add32) { u64 r = add(c, c->rax, c->rsi, 0, 32); c->rax = P(add32_keeps_upper_half, r, (c->rax & ~0xffffffffull) | r); RET; }
// add ax, si
UNIT(f_add16) { u64 r = add(c, c->rax, c->rsi, 0, 16); if (ON(add16_clears_upper_bits)) c->rax = r; else W16(rax, r); RET; }
// add ah, bl
UNIT(f_addhigh) { u64 r = add(c, P(high_byte_read_as_low, c->rax >> 8, c->rax), c->rbx, 0, 8);
    c->rax = ON(high_byte_written_to_low) ? (c->rax & ~0xffull) | r : (c->rax & ~0xff00ull) | r << 8; RET; }
// adc rax, rsi
UNIT(f_adc64) { u64 a = c->rax, r = add(c, a, c->rsi, P(adc_ignores_carry, below(c), 0), 64);
    if (ON(adc_carry_out_misses_wrap)) flags(c, CF, r < a); c->rax = r; RET; }
// sub rax, rsi
UNIT(f_sub64) { u64 a = c->rax, b = c->rsi, r = sub(c, a, b, 0, 64);
    if (ON(sub_borrow_inverted)) c->rflags ^= CF;
    if (ON(sub_overflow_uses_add_rule)) flags(c, OF, ((a ^ r) & (b ^ r)) >> 63 ? OF : 0);
    if (ON(sub_adjust_missing)) c->rflags &= ~AF;
    c->rax = P(sub_operands_swapped, r, b - a); RET; }
// sbb eax, esi
UNIT(f_sbb32) { c->rax = sub(c, c->rax, c->rsi, P(sbb_ignores_borrow, below(c), 0), 32); RET; }
// cmp eax, 5
UNIT(f_cmp32) { u64 r = sub(c, c->rax, 5, 0, 32); if (ON(cmp_writes_result)) c->rax = r; if (ON(cmp_compares_64_bits)) sub(c, c->rax, 5, 0, 64); RET; }
// cmp eax, -8
UNIT(f_cmpneg) { sub(c, c->rax, P(short_constant_not_sign_extended, 0xfffffff8u, 0xf8), 0, 32); RET; }
// inc rax
UNIT(f_inc64) { u64 k = c->rflags & CF; c->rax = add(c, c->rax, 1, 0, 64); if (!ON(inc_changes_carry)) flags(c, CF, k); RET; }
// dec eax
UNIT(f_dec32) { u64 k = c->rflags & CF; u64 r = sub(c, c->rax, 1, 0, 32); if (!ON(dec_changes_carry)) flags(c, CF, k);
    if (ON(dec_overflow_missing)) c->rflags &= ~OF; c->rax = r; RET; }
// neg rax
UNIT(f_neg64) { u64 a = c->rax; c->rax = sub(c, 0, a, 0, 64); if (ON(neg_carry_always)) c->rflags |= CF; if (ON(neg_overflow_missing)) c->rflags &= ~OF; RET; }
// and rax, rsi
UNIT(f_and64) { u64 k = c->rflags; c->rax = logic(c, c->rax & c->rsi, 64); if (ON(and_keeps_carry)) flags(c, CF, k); if (ON(and_keeps_overflow)) flags(c, OF, k); RET; }
// test al, sil
UNIT(f_test8) { logic(c, c->rax & c->rsi, P(test8_uses_32_bits, 8, 32)); RET; }
// not eax
UNIT(f_not32) { u64 r = (u32)~c->rax; if (ON(not_changes_flags)) logic(c, r, 32); c->rax = r; RET; }

// --- multiply, divide, extend
// mul rsi
UNIT(f_mul64) { u128 r = (u128)c->rax * c->rsi; if (ON(mul_as_signed)) r = (u128)((i128)(i64)c->rax * (i64)c->rsi);
    c->rax = (u64)r; c->rdx = P(mul_high_half_missing, (u64)(r >> 64), 0); flags(c, CF | OF, (u64)(r >> 64) ? CF | OF : 0); RET; }
// imul rax, rsi
UNIT(f_imul64) { i128 r = (i128)(i64)c->rax * (i64)c->rsi; int o = r != (i64)r; if (ON(imul_overflow_as_unsigned)) o = ((u128)c->rax * c->rsi) >> 64 != 0;
    c->rax = (u64)r; flags(c, CF | OF, o ? CF | OF : 0); RET; }
// div esi
UNIT(f_div32) { u64 n = P(div_ignores_high_half, c->rdx << 32 | (u32)c->rax, (u32)c->rax); u32 d = (u32)c->rsi; c->rax = (u32)(n / d); c->rdx = P(div_remainder_missing, (u32)(n % d), 0); RET; }
// idiv esi
UNIT(f_idiv32) { i64 n = (i64)(c->rdx << 32 | (u32)c->rax); i32 d = (i32)c->rsi; i64 q = n / d, r = n % d;
    if (ON(idiv_as_unsigned)) { q = (i64)((u32)c->rax / (u32)d); r = (i64)((u32)c->rax % (u32)d); }
    if (ON(idiv_rounds_down) && r && (r < 0) != (d < 0)) { q--; r += d; }
    c->rax = (u32)q; c->rdx = (u32)r; RET; }
// movzx eax, sil
UNIT(f_movzx) { c->rax = P(movzx_sign_extends, (u8)c->rsi, (u32)(i32)(int8_t)c->rsi); RET; }
// movsx rax, si
UNIT(f_movsx) { c->rax = P(movsx_zero_extends, (u64)(i64)(int16_t)c->rsi, (u16)c->rsi); if (ON(movsx_only_to_32_bits)) c->rax = (u32)c->rax; RET; }
// movsxd rax, esi
UNIT(f_movsxd) { c->rax = P(movsxd_zero_extends, (u64)(i64)(i32)c->rsi, (u32)c->rsi); RET; }
// cqo
UNIT(f_cqo) { c->rdx = P(cqo_gives_zero, (u64)((i64)c->rax >> 63), 0); RET; }

// --- shifts and rotates
static u64 shl(y0_ctx *c, u64 a, u32 n, int bits) { if (!n) return a & mask(bits); a &= mask(bits); u64 r = (n >= (u32)bits ? 0 : a << n) & mask(bits);
    u64 cf = n <= (u32)bits ? a >> (bits - n) & 1 : 0; flags(c, ALL, szp(r, bits) | cf | ((r >> (bits - 1) & 1) ^ cf ? OF : 0)); return r; }
static u64 shr(y0_ctx *c, u64 a, u32 n, int bits) { if (!n) return a & mask(bits); a &= mask(bits); u64 r = n >= (u32)bits ? 0 : a >> n;
    flags(c, ALL, szp(r, bits) | (n <= (u32)bits ? a >> (n - 1) & 1 : 0) | (a >> (bits - 1) & 1 ? OF : 0)); return r; }
static u64 sar(y0_ctx *c, u64 a, u32 n, int bits) { i64 s = (i64)(a << (64 - bits)) >> (64 - bits); if (!n) return a & mask(bits); u64 r = (u64)(s >> n) & mask(bits);
    flags(c, ALL, szp(r, bits) | (u64)(s >> (n - 1) & 1)); return r; }
// shl eax, cl
UNIT(f_shl32) { u32 n = c->rcx & 31; if (ON(shl_count_mask_63)) n = c->rcx & 63; u64 r = shl(c, c->rax, n, 32);
    if (ON(shl_zero_count_sets_flags) && !n) flags(c, SF | ZF | PF, szp(r, 32)); if (ON(shl_carry_missing) && n) c->rflags &= ~CF; if (ON(shl_overflow_missing) && n == 1) c->rflags &= ~OF; c->rax = r; RET; }
// shr rax, cl
UNIT(f_shr64) { u32 n = P(shr64_count_mask_31, c->rcx & 63, c->rcx & 31); c->rax = shr(c, c->rax, n, 64); RET; }
// shr eax, 1
UNIT(f_shr1) { c->rax = shr(c, c->rax, 1, 32); if (ON(shr_overflow_missing)) c->rflags &= ~OF; RET; }
// sar eax, 3
UNIT(f_sar32) { c->rax = P(sar_as_shr, sar(c, c->rax, 3, 32), shr(c, c->rax, 3, 32)); if (ON(sar_carry_from_wrong_bit)) c->rflags ^= CF; RET; }
// sar al, cl
UNIT(f_sar8) { u32 n = c->rcx & 31; W8(rax, sar(c, c->rax & 255, P(sar8_count_mask_7, n, n & 7), 8)); RET; }
// rol eax, cl
UNIT(f_rol32) { u32 n = c->rcx & 31; u32 a = (u32)c->rax, r = n ? a << n | a >> (32 - n) : a; if (n) { flags(c, CF, r & 1); if (ON(rol_carry_from_top)) flags(c, CF, r >> 31);
    if (n == 1) flags(c, OF, (r >> 31 ^ r) & 1 ? OF : 0); if (ON(rol_sets_zero_flag)) flags(c, ZF, r ? 0 : ZF); } c->rax = r; RET; }
// ror rax, 7
UNIT(f_ror64) { u64 a = c->rax, r = P(ror_as_rol, a >> 7 | a << 57, a << 7 | a >> 57); flags(c, CF, r >> 63); c->rax = r; RET; }
// rcl eax, 1
UNIT(f_rcl32) { u32 a = (u32)c->rax, r = a << 1 | (u32)P(rcl_ignores_carry, below(c), 0); flags(c, CF | OF, a >> 31 | ((a >> 31 ^ r >> 31) & 1 ? OF : 0)); c->rax = r; RET; }
// shld eax, esi, 5
UNIT(f_shld32) { u32 a = (u32)c->rax, b = (u32)c->rsi, r = a << 5 | P(shld_takes_low_bits, b >> 27, b & 31); flags(c, CF | SF | ZF | PF, szp(r, 32) | (a >> 27 & 1)); c->rax = r; RET; }

// --- conditions
// cmovl rax, rsi
UNIT(f_cmovl) { if (P(cmovl_ignores_overflow, less(c), !!(c->rflags & SF))) c->rax = c->rsi; RET; }
// cmovbe rax, rsi
UNIT(f_cmovbe) { if (P(cmovbe_as_below, below(c) || zero(c), below(c))) c->rax = c->rsi; RET; }
// cmovg rax, rsi
UNIT(f_cmovg) { if (P(cmovg_as_above, !zero(c) && !less(c), !zero(c) && !below(c))) c->rax = c->rsi; RET; }
// cmove eax, esi
UNIT(f_cmove32) { if (zero(c)) c->rax = (u32)c->rsi; else if (!ON(cmov32_false_keeps_upper_half)) c->rax = (u32)c->rax; RET; }
// setnp al
UNIT(f_setnp) { W8(rax, P(setnp_inverted, !(c->rflags & PF), !!(c->rflags & PF))); if (ON(setcc_clears_register)) c->rax &= 255; RET; }
// jle 1f
UNIT(f_jle) { if (!P(jle_as_less, zero(c) || less(c), less(c))) c->rax += 1; RET; }
// ja 1f
UNIT(f_ja) { if (!P(ja_as_not_below, !below(c) && !zero(c), !below(c))) c->rax += 1; RET; }
// loop 1f
UNIT(f_loop) { c->rcx--; if (!P(loop_counts_32_bits, c->rcx, (u32)c->rcx)) c->rax += 1; if (ON(loop_changes_flags)) flags(c, ZF, c->rcx ? 0 : ZF); RET; }

// --- bits and locked instructions
// bsf rax, rsi
UNIT(f_bsf) { flags(c, ZF, c->rsi ? 0 : ZF); if (c->rsi) c->rax = __builtin_ctzll(c->rsi); else if (ON(bsf_of_zero_writes)) c->rax = 64; RET; }
// bsr rax, rsi
UNIT(f_bsr) { flags(c, ZF, c->rsi ? 0 : ZF); if (c->rsi) c->rax = P(bsr_gives_leading_zeros, 63 ^ __builtin_clzll(c->rsi), __builtin_clzll(c->rsi)); if (ON(bsr_zero_flag_from_result)) flags(c, ZF, c->rax ? 0 : ZF); RET; }
// bt eax, esi
UNIT(f_bt) { flags(c, CF, (u32)c->rax >> P(bt_count_not_masked, c->rsi & 31, c->rsi & 15) & 1); RET; }
// bts dword ptr [rcx], esi
UNIT(f_btsmem) { i64 n = (i32)c->rsi; u64 at = c->rcx + P(bts_memory_stays_in_one_word, (n >> 5) * 4, 0); u32 v = LD(u32, at); flags(c, CF, v >> (n & 31) & 1); ST(u32, at, v | 1u << (n & 31)); RET; }
// btr eax, 7
UNIT(f_btr) { flags(c, CF, c->rax >> 7 & 1); if (ON(btr_carry_after_change)) c->rflags &= ~CF; c->rax = (u32)c->rax & ~0x80u; RET; }
// lock cmpxchg dword ptr [rcx], esi
UNIT(f_cmpxchg) { u32 old = LD(u32, c->rcx), a = (u32)c->rax; sub(c, a, old, 0, 32); if (ON(cmpxchg_flags_swapped)) sub(c, old, a, 0, 32);
    if (a == old) { ST(u32, c->rcx, c->rsi); if (ON(cmpxchg_clears_rax_on_success)) c->rax = a; } else if (!ON(cmpxchg_failure_keeps_rax)) c->rax = old; RET; }
// lock xadd dword ptr [rcx], esi
UNIT(f_xadd) { u32 old = LD(u32, c->rcx); u64 r = add(c, old, c->rsi, 0, 32); ST(u32, c->rcx, r); c->rsi = P(xadd_returns_new_value, old, r); RET; }
// xchg rax, rsi
UNIT(f_xchg) { u64 t = c->rax; c->rax = c->rsi; c->rsi = P(xchg_loses_one_side, t, c->rax); RET; }
// bswap eax
UNIT(f_bswap) { c->rax = P(bswap_as_64_bits, __builtin_bswap32((u32)c->rax), __builtin_bswap64(c->rax)); RET; }

// --- memory and addresses
// lea eax, [rsi + rdi*8 - 7]
UNIT(f_lea32) { u64 v = c->rsi + c->rdi * P(lea_scale_half, 8, 4) - 7; c->rax = P(lea32_keeps_64_bits, (u32)v, v); RET; }
// lea rax, [rsi + rdi*4 + 0x40]
UNIT(f_lea64) { c->rax = c->rsi + P(lea_index_cut_to_32_bits, c->rdi, (u64)(u32)c->rdi) * 4 + P(lea_forgets_offset, 0x40, 0); if (ON(lea_changes_flags)) logic(c, c->rax, 64); RET; }
// mov eax, dword ptr [rcx + 3]
UNIT(f_load32) { c->rax = P(load_rounds_address_down, LD(u32, c->rcx + 3), LD(u32, (c->rcx + 3) & ~3ull)); RET; }
// mov word ptr [rcx + 8], si
UNIT(f_store16) { if (ON(store16_writes_32_bits)) ST(u32, c->rcx + 8, c->rsi); else ST(u16, P(store_one_element_off, c->rcx + 8, c->rcx + 10), c->rsi); RET; }
// mov rax, qword ptr gs:[0x58]
UNIT(f_gs) { c->rax = LD(u64, c->gs_base + P(gs_wrong_slot, 0x58, 0x60)); RET; }
// add dword ptr [rcx + 4], esi
UNIT(f_addmem) { u64 r = add(c, LD(u32, c->rcx + 4), c->rsi, 0, 32); if (!ON(memory_result_not_stored)) ST(u32, c->rcx + 4, r); RET; }

// --- string instructions
// rep movsb byte ptr [rdi], byte ptr [rsi]
UNIT(f_repmovsb) { i64 d = P(rep_ignores_direction, c->rflags & DF, 0) ? -1 : 1; while (c->rcx) { ST(u8, c->rdi, LD(u8, c->rsi)); c->rsi += d; c->rdi += d; c->rcx--; } if (ON(rep_leaves_count)) c->rcx = 1; RET; }
// rep stosd dword ptr [rdi], eax
UNIT(f_repstosd) { i64 d = c->rflags & DF ? -4 : 4; if (ON(rep_runs_once_for_zero) && !c->rcx) c->rcx = 1; while (c->rcx) { ST(u32, c->rdi, c->rax); c->rdi += P(stosd_steps_by_one, d, d / 4); c->rcx--; } RET; }
// repne scasb al, byte ptr [rdi]
UNIT(f_scasb) { i64 d = c->rflags & DF ? -1 : 1; while (c->rcx) { sub(c, c->rax, LD(u8, c->rdi), 0, 8); c->rdi += d; c->rcx--; if (P(repne_as_repe, zero(c), !zero(c))) break; } RET; }
// cmpsb byte ptr [rsi], byte ptr [rdi]
UNIT(f_cmpsb) { i64 d = c->rflags & DF ? -1 : 1; u8 a = LD(u8, c->rsi), b = LD(u8, c->rdi); if (ON(cmps_operands_swapped)) sub(c, b, a, 0, 8); else sub(c, a, b, 0, 8); c->rsi += d; c->rdi += d; RET; }

// --- stack, call and return
// push rsi
UNIT(f_push) { LOWER; c->rsp -= 8; if (ON(push_stores_above)) ST(u64, c->rsp + 8, c->rsi); else ST(u64, c->rsp, c->rsi); UPPER; }
// pop rsi
UNIT(f_pop) { LOWER; c->rsi = LD(u64, c->rsp); if (!ON(pop_leaves_stack_pointer)) c->rsp += 8; UPPER; }
// call away
UNIT(f_call) { u64 back = hn_return; c->rsp -= 8; if (!ON(call_without_return_address)) ST(u64, c->rsp, back); hn_find(hn_helper)(c); RET; }
// ret 0x10
UNIT(f_retn) { c->rsp += P(ret_forgets_arguments, 0x18, 8); }
// leave
UNIT(f_leave) { LOWER; c->rsp = c->rbp; c->rbp = LD(u64, c->rsp); c->rsp += P(leave_forgets_pop, 8, 0); UPPER; }
// L2 helper
UNIT(f_helper) { c->rax = c->rax + c->rsi * 2 + 1; RET; }

// --- floating point. The chip runs with FPCR.AH = 1, as in the app
#define S1(i) c->xmm[1].f[i]
#define X(n) vld1q_f32(c->xmm[n].f)
#define SETX(n, v) vst1q_f32(c->xmm[n].f, v)
static float32x4_t pinned_add(float32x4_t a, float32x4_t b) { float32x4_t r; __asm__("fadd %0.4s, %1.4s, %2.4s" : "=w"(r) : "w"(a), "w"(b)); return r; }
static float32x4_t pinned_mul(float32x4_t a, float32x4_t b) { float32x4_t r; __asm__("fmul %0.4s, %1.4s, %2.4s" : "=w"(r) : "w"(a), "w"(b)); return r; }
static float32x4_t with_ah(int on, float32x4_t a, float32x4_t b) { // the same add with the chip's Intel mode on or off
    u64 old; float32x4_t r;
    __asm__ volatile("mrs %0, fpcr" : "=r"(old));
    __asm__ volatile("msr fpcr, %3\nisb\nfadd %0.4s, %1.4s, %2.4s\nmsr fpcr, %4\nisb" : "=&w"(r) : "w"(a), "w"(b), "r"(on ? old : old & ~2ull), "r"(old));
    return r;
}
// addps xmm0, xmm1
UNIT(f_addps) { float32x4_t r = pinned_add(P(addps_nan_operands_swapped, X(0), X(1)), P(addps_nan_operands_swapped, X(1), X(0))); if (ON(addps_without_ah)) r = with_ah(0, X(0), X(1));
    if (ON(addps_drops_top_lane)) r = vsetq_lane_f32(c->xmm[0].f[3], r, 3); SETX(0, r); RET; }
// mulss xmm0, xmm1
UNIT(f_mulss) { float32x4_t r = pinned_mul(X(0), X(1)); if (ON(mulss_writes_all_lanes)) SETX(0, r); else if (ON(mulss_clears_upper_lanes)) { c->xmm[0].q[1] = 0; c->xmm[0].q[0] = 0; c->xmm[0].f[0] = vgetq_lane_f32(r, 0); }
    else c->xmm[0].f[0] = vgetq_lane_f32(r, 0); RET; }
// subsd xmm0, xmm1
UNIT(f_subsd) { double a = c->xmm[0].g[0], b = c->xmm[1].g[0], r; if (ON(subsd_in_single_precision)) r = (float)a - (float)b; else __asm__("fsub %d0, %d1, %d2" : "=w"(r) : "w"(a), "w"(b)); c->xmm[0].g[0] = r; RET; }
// divps xmm0, xmm1
UNIT(f_divps) { float32x4_t a = X(0), b = X(1), r; if (ON(divps_by_reciprocal)) r = pinned_mul(a, vdivq_f32(vdupq_n_f32(1), b)); else __asm__("fdiv %0.4s, %1.4s, %2.4s" : "=w"(r) : "w"(a), "w"(b)); SETX(0, r); RET; }
// minss xmm0, xmm1
UNIT(f_minss) { float a = c->xmm[0].f[0], b = c->xmm[1].f[0]; if (ON(minss_keeps_first_when_equal)) { if (b < a || a != a || b != b) c->xmm[0].d[0] = c->xmm[1].d[0]; } else if (ON(minss_nan_gives_number)) { if (!(a < b) && b == b) c->xmm[0].d[0] = c->xmm[1].d[0]; }
    else if (!(a < b)) c->xmm[0].d[0] = c->xmm[1].d[0]; RET; }
// maxps xmm0, xmm1
UNIT(f_maxps) { for (int i = 0; i < 4; i++) { float a = c->xmm[0].f[i], b = c->xmm[1].f[i]; if (P(maxps_nan_keeps_first, !(a > b), b >= a)) c->xmm[0].d[i] = c->xmm[1].d[i]; } RET; }
// sqrtss xmm0, xmm1
UNIT(f_sqrtss) { u32 v = c->xmm[1].d[0], r; float f; if ((v & 0x7fffffff) > 0x7f800000) r = v | 0x400000; else if (v >> 31 && v << 1) r = P(sqrt_of_negative_positive_nan, 0xffc00000u, 0x7fc00000u); else { memcpy(&f, &v, 4); f = sqrtf(f); memcpy(&r, &f, 4); } c->xmm[0].d[0] = r; RET; }
// ucomiss xmm0, xmm1
UNIT(f_ucomiss) { float a = c->xmm[0].f[0], b = c->xmm[1].f[0]; u64 f = a != a || b != b ? P(ucomiss_nan_as_less, ZF | PF | CF, CF) : a < b ? CF : a == b ? ZF : 0; if (ON(ucomiss_nan_without_parity)) f &= ~(u64)PF;
    flags(c, ON(ucomiss_keeps_overflow) ? ALL & ~OF : ALL, f); RET; }
// cmpltps xmm0, xmm1
UNIT(f_cmpltps) { for (int i = 0; i < 4; i++) c->xmm[0].d[i] = P(cmpltps_as_not_greater_equal, c->xmm[0].f[i] < c->xmm[1].f[i], !(c->xmm[0].f[i] >= c->xmm[1].f[i])) ? P(compare_gives_one, ~0u, 1u) : 0; RET; }
// cvttss2si eax, xmm1
UNIT(f_cvttss2si) { float v = c->xmm[1].f[0]; c->rax = v >= -2147483648.f && v < 2147483648.f ? (u32)(i32)P(cvttss2si_rounds, v, rintf(v)) : P(cvttss2si_saturates, 0x80000000u, v > 0 ? 0x7fffffffu : v < 0 ? 0x80000000u : 0); RET; }
// cvtss2si eax, xmm1
UNIT(f_cvtss2si) { float v = c->xmm[1].f[0], r = ON(cvtss2si_half_away_from_zero) ? roundf(v) : rintf(v); c->rax = r >= -2147483648.f && r < 2147483648.f ? (u32)(i32)r : 0x80000000u; RET; }
// cvtsi2ss xmm0, rsi
UNIT(f_cvtsi2ss) { c->xmm[0].f[0] = P(cvtsi2ss_through_double, (float)(i64)c->rsi, (float)(double)(i64)c->rsi); if (ON(cvtsi2ss_as_unsigned)) c->xmm[0].f[0] = (float)c->rsi; RET; }
// cvtdq2ps xmm0, xmm1
UNIT(f_cvtdq2ps) { for (int i = 0; i < 4; i++) c->xmm[0].f[i] = P(cvtdq2ps_as_unsigned, (float)c->xmm[1].sd[i], (float)c->xmm[1].d[i]); RET; }
// cvtsd2ss xmm0, xmm1
UNIT(f_cvtsd2ss) { u64 v = c->xmm[1].q[0]; if (v << 1 > 0xffe0000000000000ull) c->xmm[0].d[0] = (u32)(v >> 63) << 31 | 0x7fc00000u | (u32)P(cvtsd2ss_drops_nan_bits, v >> 29 & 0x3fffff, 0); else c->xmm[0].f[0] = (float)c->xmm[1].g[0]; RET; }

// --- whole-number and moving vector instructions
// movss xmm0, xmm1
UNIT(f_movss) { c->xmm[0].d[0] = c->xmm[1].d[0]; if (ON(movss_register_clears_upper)) { c->xmm[0].d[1] = 0; c->xmm[0].q[1] = 0; } RET; }
// movss xmm0, dword ptr [rcx + 4]
UNIT(f_movssload) { u32 v = LD(u32, c->rcx + 4); if (!ON(movss_load_keeps_upper)) c->xmm[0].q[0] = c->xmm[0].q[1] = 0; c->xmm[0].d[0] = v; RET; }
// movups xmmword ptr [rcx + 3], xmm1
UNIT(f_movups) { if (ON(movups_rounds_address_down)) memcpy((void *)((c->rcx + 3) & ~15ull), &c->xmm[1], 16); else memcpy((void *)(c->rcx + 3), &c->xmm[1], P(movups_stores_8_bytes, 16, 8)); RET; }
// shufps xmm0, xmm1, 0x93
UNIT(f_shufps) { y0_xmm a = c->xmm[0], b = c->xmm[1]; c->xmm[0].d[0] = a.d[3]; c->xmm[0].d[1] = a.d[0]; c->xmm[0].d[2] = P(shufps_wrong_source, b.d[1], a.d[1]); c->xmm[0].d[3] = P(shufps_wrong_lane, b.d[2], b.d[3]); RET; }
// punpcklbw xmm0, xmm1
UNIT(f_punpcklbw) { y0_xmm a = c->xmm[0], b = c->xmm[1]; for (int i = 0; i < 8; i++) { c->xmm[0].b[2 * i] = P(unpack_order_swapped, a.b[i], b.b[i]); c->xmm[0].b[2 * i + 1] = P(unpack_order_swapped, b.b[i], a.b[i]); } RET; }
// paddd xmm0, xmm1
UNIT(f_paddd) { if (ON(paddd_carries_between_lanes)) { c->xmm[0].q[0] += c->xmm[1].q[0]; c->xmm[0].q[1] += c->xmm[1].q[1]; } else for (int i = 0; i < 4; i++) c->xmm[0].d[i] += c->xmm[1].d[i]; RET; }
// packuswb xmm0, xmm1
UNIT(f_packuswb) { y0_xmm a = c->xmm[0], b = c->xmm[1]; for (int i = 0; i < 16; i++) { int v = i < 8 ? a.sw[i] : b.sw[i - 8]; c->xmm[0].b[i] = ON(pack_cuts_instead_of_limits) ? (u8)v : v < 0 ? P(packuswb_source_unsigned, 0, 255) : v > 255 ? 255 : v; } RET; }
// pmaxsw xmm0, xmm1
UNIT(f_pmaxsw) { for (int i = 0; i < 8; i++) if (P(pmaxsw_as_unsigned, c->xmm[1].sw[i] > c->xmm[0].sw[i], c->xmm[1].w[i] > c->xmm[0].w[i])) c->xmm[0].w[i] = c->xmm[1].w[i]; RET; }
// psrlq xmm0, xmm1
UNIT(f_psrlq) { u64 n = c->xmm[1].q[0]; for (int i = 0; i < 2; i++) c->xmm[0].q[i] = n > 63 ? P(vector_shift_count_wraps, 0, c->xmm[0].q[i] >> (n & 63)) : c->xmm[0].q[i] >> n; RET; }
// psraw xmm0, 1
UNIT(f_psraw) { for (int i = 0; i < 8; i++) c->xmm[0].w[i] = (u16)P(psraw_as_psrlw, c->xmm[0].sw[i] >> 1, c->xmm[0].w[i] >> 1); RET; }
// pcmpgtd xmm0, xmm1
UNIT(f_pcmpgtd) { for (int i = 0; i < 4; i++) c->xmm[0].d[i] = P(pcmpgtd_as_unsigned, c->xmm[0].sd[i] > c->xmm[1].sd[i], c->xmm[0].d[i] > c->xmm[1].d[i]) ? ~0u : 0; RET; }
// pmulhw xmm0, xmm1
UNIT(f_pmulhw) { for (int i = 0; i < 8; i++) c->xmm[0].w[i] = (u16)P(pmulhw_as_unsigned, (c->xmm[0].sw[i] * c->xmm[1].sw[i]) >> 16, (i32)(((u32)c->xmm[0].w[i] * c->xmm[1].w[i]) >> 16)); RET; }
// movmskps eax, xmm1
UNIT(f_movmskps) { u32 r = 0; for (int i = 0; i < 4; i++) r |= (c->xmm[1].d[i] >> 31) << P(movmskps_lanes_reversed, i, 3 - i); c->rax = r; RET; }
// pshufb xmm0, xmm1
UNIT(f_pshufb) { y0_xmm a = c->xmm[0], b = c->xmm[1]; for (int i = 0; i < 16; i++) c->xmm[0].b[i] = b.b[i] & P(pshufb_top_bit_ignored, 128, 0) ? 0 : a.b[b.b[i] & 15]; RET; }
// pminud xmm0, xmm1
UNIT(f_pminud) { for (int i = 0; i < 4; i++) if (P(pminud_as_signed, c->xmm[1].d[i] < c->xmm[0].d[i], c->xmm[1].sd[i] < c->xmm[0].sd[i])) c->xmm[0].d[i] = c->xmm[1].d[i]; RET; }
// roundss xmm0, xmm1, 1
UNIT(f_roundss) { u32 v = c->xmm[1].d[0]; float f; if ((v & 0x7fffffff) > 0x7f800000) c->xmm[0].d[0] = v | 0x400000; else { memcpy(&f, &v, 4); c->xmm[0].f[0] = P(roundss_toward_zero, floorf(f), truncf(f)); } RET; }
// haddps xmm0, xmm1
UNIT(f_haddps) { float32x4_t a = X(0), b = X(1); SETX(0, ON(haddps_adds_vertically) ? vaddq_f32(a, b) : vpaddq_f32(a, b)); RET; }

// --- AVX
// vaddps ymm0, ymm1, ymm2
UNIT(f_vaddps) { SETX(0, pinned_add(X(1), X(2))); if (!ON(ymm_upper_half_forgotten)) vst1q_f32(c->ymmh[0].f, pinned_add(vld1q_f32(c->ymmh[1].f), vld1q_f32(c->ymmh[2].f))); RET; }
// vmovaps xmm0, xmm1
UNIT(f_vmovaps) { c->xmm[0] = c->xmm[1]; if (!ON(vex_xmm_keeps_upper_half)) c->ymmh[0].q[0] = c->ymmh[0].q[1] = 0; RET; }
// movaps xmm0, xmm1
UNIT(f_movaps) { c->xmm[0] = c->xmm[1]; if (ON(sse_clears_upper_half)) c->ymmh[0].q[0] = c->ymmh[0].q[1] = 0; RET; }
// vperm2f128 ymm0, ymm1, ymm2, 0x31
UNIT(f_vperm2f128) { y0_xmm a = c->ymmh[1], b = P(vperm2f128_wrong_half, c->ymmh[2], c->xmm[2]); c->xmm[0] = a; c->ymmh[0] = b; RET; }
// vblendps ymm0, ymm1, ymm2, 0xc3
UNIT(f_vblendps) { u32 m = P(vblendps_same_mask_twice, 0xc3, 0x33); for (int i = 0; i < 4; i++) { c->xmm[0].d[i] = c->xmm[m >> i & 1 ? 2 : 1].d[i]; c->ymmh[0].d[i] = c->ymmh[m >> (4 + i) & 1 ? 2 : 1].d[i]; } RET; }
// vdpps ymm0, ymm1, ymm2, 0xf1
UNIT(f_vdpps) { for (int h = 0; h < 2; h++) { y0_xmm *a = h ? c->ymmh : c->xmm, r = {{0}}; float32x4_t p = pinned_mul(vld1q_f32(a[1].f), vld1q_f32(a[2].f)); float v[4]; vst1q_f32(v, p);
    r.f[0] = ON(dot_product_adds_in_a_row) ? ((v[0] + v[1]) + v[2]) + v[3] : (v[0] + v[1]) + (v[2] + v[3]); a[0] = r; } RET; }
// vzeroupper
UNIT(f_vzeroupper) { for (int i = 0; i < P(vzeroupper_misses_high_registers, 16, 8); i++) c->ymmh[i].q[0] = c->ymmh[i].q[1] = 0; RET; }
// vmaskmovps ymmword ptr [rcx], ymm1, ymm2
UNIT(f_vmaskmov) { for (int i = 0; i < 8; i++) { y0_xmm *m = i < 4 ? c->xmm : c->ymmh; if (m[1].d[i & 3] >> 31) ST(u32, c->rcx + 4 * i, m[2].d[i & 3]); else if (ON(maskmov_writes_zero_for_unset)) ST(u32, c->rcx + 4 * i, 0); } RET; }

// The same made-up table as MadeTable in test_l1_l2.py: right to 12 bits, cut off below that.
static u32 test_reciprocal(int square_root, u32 x) {
    u32 sign = x & 0x80000000u, size = x & 0x7fffffff;
    if (size > 0x7f800000) return x | 0x400000;
    if (size < 0x800000) return sign | 0x7f800000;
    if (square_root && sign) return 0xffc00000;
    if (size == 0x7f800000 || (!square_root && size > 0x7e7fe800)) return sign;
    float f; memcpy(&f, &size, 4); double v = f; float r = (float)(square_root ? 1 / sqrt(v) : 1 / v); memcpy(&size, &r, 4);
    return sign | (size & ~0x7ffu);
}

// --- whole functions, for L2
#define PUSH(r) c->rsp -= 8; ST(u64, c->rsp, c->r)
#define POP(r) c->r = LD(u64, c->rsp); c->rsp += 8
// L2 push rbx; push rdi; sub rsp, 0x28; mov rbx, rcx; mov edi, edx; call g_leaf; add rax, rbx; add rax, r10; add eax, edi; add rsp, 0x28; pop rdi; pop rbx; ret
UNIT(g_frame) { PUSH(rbx); PUSH(rdi); c->rsp = sub(c, c->rsp, 0x28, 0, 64); c->rbx = c->rcx; c->rdi = (u32)c->rdx;
    u64 before = c->r10;
    c->rsp -= 8; ST(u64, c->rsp, hn_after_call); hn_find(hn_leaf)(c); if (ON(called_function_change_lost)) c->r10 = before;
    c->rax = add(c, c->rax, c->rbx, 0, 64); c->rax = add(c, c->rax, c->r10, 0, 64); c->rax = add(c, c->rax, c->rdi, 0, 32); c->rsp = add(c, c->rsp, 0x28, 0, 64);
    if (ON(saved_registers_popped_in_wrong_order)) { POP(rbx); POP(rdi); } else { POP(rdi); if (ON(saved_register_not_restored)) c->rsp += 8; else { POP(rbx); } } RET;
    if (MAY(flags_left_different)) c->rflags ^= ALL;
    if (MAY(scratch_registers_left_different)) { c->rcx = ~c->rcx; c->rdx++; c->r8 = c->r9 = c->r10 = c->r11 = 7; for (int i = 1; i < 6; i++) c->xmm[i].q[1] ^= 1; for (int i = 0; i < 16; i++) c->ymmh[i].q[0] ^= 1; }
    if (MAY(used_up_stack_left_different)) for (int i = 1; i < 9; i++) ST(u64, c->rsp - 8 * i, i);
    if (ON(kept_vector_changed)) c->xmm[6].d[3] ^= 1;
    if (ON(caller_stack_changed)) ST(u8, c->rsp + 40, LD(u8, c->rsp + 40) + 1);
    if (ON(direction_flag_left_set)) c->rflags |= DF; }
// L2 lea rax, [r8 + r9*2]; mov r10, 0x77; ret
UNIT(g_leaf) { c->rax = P(call_arguments_swapped, c->r8 + c->r9 * 2, c->r9 + c->r8 * 2); c->r10 = 0x77; RET; }
// L2 mov rax, qword ptr [rsp + 0x28]; add rax, qword ptr [rsp + 0x30]; mov qword ptr [rsp + 8], rcx; ret
UNIT(g_stackargs) { u64 a = LD(u64, c->rsp + P(fifth_argument_from_wrong_slot, 0x28, 0x20)); c->rax = add(c, a, LD(u64, c->rsp + 0x30), 0, 64); if (!ON(home_slot_not_written)) ST(u64, c->rsp + 8, c->rcx); RET; }
// L2 xor eax, eax; mov ecx, 8; 1: movzx r8d, byte ptr [rdx]; add eax, r8d; inc rdx; dec ecx; jne 1b; ret
UNIT(g_loop) { c->rax = logic(c, 0, 64); c->rcx = 8; if (ON(loop_runs_once_less)) c->rcx = 7; do { c->r8 = LD(u8, c->rdx); c->rax = add(c, c->rax, c->r8, 0, 32); u64 k = c->rflags; c->rdx = add(c, c->rdx, 1, 0, 64);
    c->rcx = sub(c, c->rcx, 1, 0, 32); flags(c, CF, k); } while (!zero(c)); RET; }
// L2 mov eax, 1; cmp rcx, 0x12345678; jne 1f; mov eax, 2; 1: ret
UNIT(g_rare) { c->rax = 1; sub(c, c->rcx, 0x12345678, 0, 64); if (zero(c)) c->rax = P(rare_path_wrong, 2, 3); RET; }
// L2 movsxd rax, dword ptr [rcx + 4]; lea rax, [rdx + rax*4]; mov dword ptr [r8], eax; ret
UNIT(g_table) { c->rax = P(loaded_index_zero_extended, (u64)(i64)(i32)LD(u32, c->rcx + 4), (u64)LD(u32, c->rcx + 4)); c->rax = c->rdx + c->rax * 4; ST(u32, c->r8, c->rax); RET; }
// L2 rcpps xmm2, xmm0; mulps xmm2, xmm1; movups xmmword ptr [rcx], xmm2; ret
UNIT(g_rcp) { for (int i = 0; i < 4; i++) c->xmm[2].d[i] = ON(reciprocal_exact_not_recorded) ? ({ float f = 1 / c->xmm[0].f[i]; u32 v; memcpy(&v, &f, 4); v; }) : test_reciprocal(0, c->xmm[0].d[i]); SETX(2, pinned_mul(X(2), X(1))); memcpy((void *)c->rcx, &c->xmm[2], 16); RET; }
// L2 rsqrtss xmm0, xmm1; ret
UNIT(g_rsqrt) { c->xmm[0].d[0] = test_reciprocal(1, c->xmm[1].d[0]); if (ON(rsqrtss_last_bit)) c->xmm[0].d[0] ^= 1; RET; }
