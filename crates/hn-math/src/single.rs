//! The functions on 32-bit floats. Ported from musl 1.2.3, `src/math/*.c`.
//!
//! asinf, acosf, atanf, atan2f, log10f, sinf, cosf, tanf: Copyright (C) 1993 by Sun Microsystems, Inc.
//! expf, logf, powf: Copyright (c) 2017-2018, Arm Limited. The others: Rich Felker and others. See `LICENSE-musl`.
// x - x and the like are musl's way to make a not-a-number out of an infinity, and to pass one on.
#![allow(clippy::eq_op)]
use crate::{fused, reduce::rem_pio2f, tables::*};

const fn f(bits: u64) -> f64 {
    f64::from_bits(bits)
}
const fn s(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// 2^-120. Added to a result only to make it inexact; it changes no bits when rounding to nearest.
const TINY: f32 = s(0x0380_0000);
const PI_2: f64 = std::f64::consts::FRAC_PI_2;
const PIO2_HI: f32 = s(0x3fc9_0fda);
const PIO2_LO: f32 = s(0x33a2_2168);

/// The rational function that asinf and acosf share.
fn arc(z: f32) -> f32 {
    let p = z * fused(z, fused(z, s(0xbc0d_d36b), s(0xbd2f_13ba)), s(0x3e2a_aa75));
    let q = fused(z, s(0xbf34_e5ae), 1.0);
    p / q
}

pub fn asinf(x: f32) -> f32 {
    let ix = x.to_bits() & 0x7fff_ffff;
    if ix >= 0x3f80_0000 {
        if ix == 0x3f80_0000 {
            return fused(f64::from(x), PI_2, f64::from(TINY)) as f32;
        }
        return 0.0 / (x - x);
    }
    if ix < 0x3f00_0000 {
        if (0x0080_0000..0x3980_0000).contains(&ix) {
            return x;
        }
        return fused(x, arc(x * x), x);
    }
    let z = (1.0 - x.abs()) * 0.5;
    let root = f64::from(z).sqrt();
    let y = fused(-2.0, fused(root, f64::from(arc(z)), root), PI_2) as f32;
    if x.is_sign_negative() { -y } else { y }
}

pub fn acosf(x: f32) -> f32 {
    let hx = x.to_bits();
    let ix = hx & 0x7fff_ffff;
    if ix >= 0x3f80_0000 {
        if ix == 0x3f80_0000 {
            return if hx >> 31 != 0 {
                2.0 * PIO2_HI + TINY
            } else {
                0.0
            };
        }
        return 0.0 / (x - x);
    }
    if ix < 0x3f00_0000 {
        if ix <= 0x3280_0000 {
            return PIO2_HI + TINY;
        }
        return PIO2_HI - (x - fused(-x, arc(x * x), PIO2_LO));
    }
    if hx >> 31 != 0 {
        let z = (1.0 + x) * 0.5;
        let root = z.sqrt();
        let w = fused(arc(z), root, -PIO2_LO);
        return 2.0 * (PIO2_HI - (root + w));
    }
    let z = (1.0 - x) * 0.5;
    let root = z.sqrt();
    let high = f32::from_bits(root.to_bits() & 0xffff_f000);
    let c = fused(-high, high, z) / (root + high);
    let w = fused(arc(z), root, c);
    2.0 * (high + w)
}

pub fn atanf(x: f32) -> f32 {
    const HI: [f32; 4] = [s(0x3eed_6338), s(0x3f49_0fda), s(0x3f7b_985e), PIO2_HI];
    const LO: [f32; 4] = [s(0x31ac_3769), s(0x3322_2168), s(0x3314_0fb4), PIO2_LO];
    const A: [f32; 5] = [
        s(0x3eaa_aaa9),
        s(0xbe4c_ca98),
        s(0x3e11_f50d),
        s(0xbdda_1247),
        s(0x3d7c_ac25),
    ];
    let negative = x.is_sign_negative();
    let ix = x.to_bits() & 0x7fff_ffff;
    if ix >= 0x4c80_0000 {
        if x.is_nan() {
            return x;
        }
        let z = HI[3] + TINY;
        return if negative { -z } else { z };
    }
    let (part, x) = if ix < 0x3ee0_0000 {
        if ix < 0x3980_0000 {
            return x;
        }
        (None, x)
    } else {
        let x = x.abs();
        if ix < 0x3f30_0000 {
            (Some(0), fused(2.0, x, -1.0) / (2.0 + x))
        } else if ix < 0x3f98_0000 {
            (Some(1), (x - 1.0) / (x + 1.0))
        } else if ix < 0x401c_0000 {
            (Some(2), (x - 1.5) / fused(1.5, x, 1.0))
        } else {
            (Some(3), -1.0 / x)
        }
    };
    let z = x * x;
    let w = z * z;
    let s1 = z * fused(w, fused(w, A[4], A[2]), A[0]);
    let s2 = w * fused(w, A[3], A[1]);
    let Some(i) = part else {
        return fused(-x, s1 + s2, x);
    };
    let z = HI[i] - (fused(x, s1 + s2, -LO[i]) - x);
    if negative { -z } else { z }
}

pub fn atan2f(y: f32, x: f32) -> f32 {
    const PI: f32 = s(0x4049_0fdb);
    const PI_LO: f32 = s(0xb3bb_bd2e);
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let (ix, iy) = (x.to_bits(), y.to_bits());
    if ix == 0x3f80_0000 {
        return atanf(y);
    }
    let (x_negative, y_negative) = (ix >> 31 != 0, iy >> 31 != 0);
    let (ix, iy) = (ix & 0x7fff_ffff, iy & 0x7fff_ffff);
    let signed = |v: f32| if y_negative { -v } else { v };
    if iy == 0 {
        return if x_negative { signed(PI) } else { y };
    }
    if ix == 0 {
        return signed(PI / 2.0);
    }
    if ix == 0x7f80_0000 {
        return signed(match (iy == 0x7f80_0000, x_negative) {
            (true, false) => PI / 4.0,
            (true, true) => 3.0 * PI / 4.0,
            (false, false) => 0.0,
            (false, true) => PI,
        });
    }
    if ix + (26 << 23) < iy || iy == 0x7f80_0000 {
        return signed(PI / 2.0);
    }
    let z = if x_negative && iy + (26 << 23) < ix {
        0.0
    } else {
        atanf((y / x).abs())
    };
    match (x_negative, y_negative) {
        (false, false) => z,
        (false, true) => -z,
        (true, false) => PI - (z - PI_LO),
        (true, true) => (z - PI_LO) - PI,
    }
}

/// sin on [-pi/4, pi/4].
fn sin_near(x: f64) -> f32 {
    let z = x * x;
    let w = z * z;
    let r = fused(z, f(0x3ec6_cd87_8c3b_46a7), f(0xbf2a_00f9_e2ca_e774));
    let s = z * x;
    let start = fused(
        s,
        fused(z, f(0x3f81_1110_896e_fbb2), f(0xbfc5_5555_54cb_ac77)),
        x,
    );
    fused(s * w, r, start) as f32
}

/// cos on [-pi/4, pi/4].
fn cos_near(x: f64) -> f32 {
    let z = x * x;
    let w = z * z;
    let r = fused(z, f(0x3ef9_9342_e0ee_5069), f(0xbf56_c087_e80f_1e27));
    let start = fused(
        w,
        f(0x3fa5_5553_e105_3a42),
        fused(z, f(0xbfdf_ffff_fd0c_5e81), 1.0),
    );
    fused(w * z, r, start) as f32
}

/// tan on [-pi/4, pi/4], or -1/tan.
fn tan_near(x: f64, odd: bool) -> f32 {
    const T: [f64; 6] = [
        f(0x3fd5_554d_3418_c99f),
        f(0x3fc1_12fd_3899_9f72),
        f(0x3fab_54c9_1d86_5afe),
        f(0x3f99_1df3_908c_33ce),
        f(0x3f68_5dad_fcec_f44e),
        f(0x3f83_62b9_bf97_1bcd),
    ];
    let z = x * x;
    let r = fused(z, T[5], T[4]);
    let t = fused(z, T[3], T[2]);
    let w = z * z;
    let s = z * x;
    let u = fused(z, T[1], T[0]);
    let r = fused(s * w, fused(w, r, t), fused(s, u, x));
    (if odd { -1.0 / r } else { r }) as f32
}

/// x moved towards zero by `quarters` quarter turns, in double precision.
fn turned(x: f32, quarters: f64) -> f64 {
    let turn = quarters * PI_2;
    if x.is_sign_negative() {
        f64::from(x) + turn
    } else {
        f64::from(x) - turn
    }
}

pub fn sinf(x: f32) -> f32 {
    let negative = x.is_sign_negative();
    match x.to_bits() & 0x7fff_ffff {
        0..0x3980_0000 => x,
        0x3980_0000..=0x3f49_0fda => sin_near(f64::from(x)),
        0x3f49_0fdb..=0x4016_cbe3 if negative => -cos_near(turned(x, 1.0)),
        0x3f49_0fdb..=0x4016_cbe3 => cos_near(turned(x, 1.0)),
        0x4016_cbe4..=0x407b_53d1 => sin_near(-turned(x, 2.0)),
        0x407b_53d2..=0x40af_eddf if negative => cos_near(turned(x, 3.0)),
        0x407b_53d2..=0x40af_eddf => -cos_near(turned(x, 3.0)),
        0x40af_ede0..=0x40e2_31d5 => sin_near(turned(x, 4.0)),
        0x7f80_0000.. => x - x,
        _ => {
            let (n, y) = rem_pio2f(x);
            match n & 3 {
                0 => sin_near(y),
                1 => cos_near(y),
                2 => sin_near(-y),
                _ => -cos_near(y),
            }
        }
    }
}

pub fn cosf(x: f32) -> f32 {
    let negative = x.is_sign_negative();
    match x.to_bits() & 0x7fff_ffff {
        0..0x3980_0000 => 1.0,
        0x3980_0000..=0x3f49_0fda => cos_near(f64::from(x)),
        0x3f49_0fdb..=0x4016_cbe3 if negative => sin_near(turned(x, 1.0)),
        0x3f49_0fdb..=0x4016_cbe3 => sin_near(PI_2 - f64::from(x)),
        0x4016_cbe4..=0x407b_53d1 => -cos_near(turned(x, 2.0)),
        0x407b_53d2..=0x40af_eddf if negative => sin_near(f64::from(-x) - 3.0 * PI_2),
        0x407b_53d2..=0x40af_eddf => sin_near(turned(x, 3.0)),
        0x40af_ede0..=0x40e2_31d5 => cos_near(turned(x, 4.0)),
        0x7f80_0000.. => x - x,
        _ => {
            let (n, y) = rem_pio2f(x);
            match n & 3 {
                0 => cos_near(y),
                1 => sin_near(-y),
                2 => -cos_near(y),
                _ => sin_near(y),
            }
        }
    }
}

pub fn tanf(x: f32) -> f32 {
    match x.to_bits() & 0x7fff_ffff {
        0..0x3980_0000 => x,
        0x3980_0000..=0x3f49_0fda => tan_near(f64::from(x), false),
        0x3f49_0fdb..=0x4016_cbe3 => tan_near(turned(x, 1.0), true),
        0x4016_cbe4..=0x407b_53d1 => tan_near(turned(x, 2.0), false),
        0x407b_53d2..=0x40af_eddf => tan_near(turned(x, 3.0), true),
        0x40af_ede0..=0x40e2_31d5 => tan_near(turned(x, 4.0), false),
        0x7f80_0000.. => x - x,
        _ => {
            let (n, y) = rem_pio2f(x);
            tan_near(y, n & 1 != 0)
        }
    }
}

/// A result too large (`true`) or too small for a float.
fn out_of_range(negative: bool, large: bool) -> f32 {
    let end = if large { f32::INFINITY } else { 0.0 };
    if negative { -end } else { end }
}

pub fn expf(x: f32) -> f32 {
    if x.to_bits() >> 20 & 0x7ff >= 0x42b {
        // |x| >= 88, or not a number
        if x == f32::NEG_INFINITY {
            return 0.0;
        }
        if x.to_bits() >> 20 & 0x7ff >= 0x7f8 {
            return x + x;
        }
        if x > s(0x42b1_7217) {
            return out_of_range(false, true);
        }
        if x < s(0xc2cf_f1b4) {
            return out_of_range(false, false);
        }
    }
    let z = EXPF_INV_LN2_SCALED * f64::from(x);
    let kd = z + EXPF_SHIFT;
    let k = kd.to_bits();
    let r = z - (kd - EXPF_SHIFT);
    exp2_near(r, k, k, &EXPF_POLY_SCALED)
}

/// 2^(r/32) times the power of two that the bits `k` stand for. `sign_k` is k with the sign of the result added.
fn exp2_near(r: f64, k: u64, sign_k: u64, c: &[f64; 3]) -> f32 {
    let scale = f(EXPF[(k % 32) as usize].wrapping_add(sign_k << 47));
    let z = fused(c[0], r, c[1]);
    let r2 = r * r;
    let y = fused(c[2], r, 1.0);
    let y = fused(z, r2, y);
    (y * scale) as f32
}

pub fn logf(x: f32) -> f32 {
    let mut ix = x.to_bits();
    if ix == 0x3f80_0000 {
        return 0.0;
    }
    if !(0x0080_0000..0x7f80_0000).contains(&ix) {
        if ix << 1 == 0 {
            return f32::NEG_INFINITY;
        }
        if ix == 0x7f80_0000 {
            return x;
        }
        if ix >> 31 != 0 || x.is_nan() {
            return (x - x) / (x - x);
        }
        ix = (x * 8_388_608.0).to_bits() - (23 << 23);
    }
    let tmp = ix.wrapping_sub(0x3f33_0000);
    let [invc, logc] = LOGF[(tmp >> 19) as usize % 16];
    let k = tmp as i32 >> 23;
    let z = f64::from(f32::from_bits(ix.wrapping_sub(tmp & 0xff80_0000)));
    let r = fused(z, invc, -1.0);
    let y0 = fused(f64::from(k), LN2, logc);
    let r2 = r * r;
    let y = fused(LOGF_POLY[1], r, LOGF_POLY[2]);
    let y = fused(LOGF_POLY[0], r2, y);
    fused(y, r2, y0 + r) as f32
}

pub fn log10f(x: f32) -> f32 {
    const IVLN10_HI: f32 = s(0x3ede_6000);
    const IVLN10_LO: f32 = s(0xb804_ead9);
    const LOG10_2_HI: f32 = s(0x3e9a_2080);
    const LOG10_2_LO: f32 = s(0x3554_27db);
    const LG: [f32; 4] = [
        s(0x3f2a_aaaa),
        s(0x3ecc_ce13),
        s(0x3e91_e9ee),
        s(0x3e78_9e26),
    ];
    let mut ix = x.to_bits();
    let mut k = 0;
    if ix < 0x0080_0000 || ix >> 31 != 0 {
        if ix << 1 == 0 {
            return -1.0 / (x * x);
        }
        if ix >> 31 != 0 {
            return (x - x) / 0.0;
        }
        k -= 25;
        ix = (x * 33_554_432.0).to_bits();
    } else if ix >= 0x7f80_0000 {
        return x;
    } else if ix == 0x3f80_0000 {
        return 0.0;
    }
    ix += 0x3f80_0000 - 0x3f35_04f3;
    k += (ix >> 23) as i32 - 0x7f;
    let x = f32::from_bits((ix & 0x007f_ffff) + 0x3f35_04f3);

    let f = x - 1.0;
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * fused(w, LG[3], LG[1]);
    let t2 = z * fused(w, LG[2], LG[0]);
    let r = t2 + t1;
    let half = 0.5 * f * f;
    let hi = f32::from_bits((f - half).to_bits() & 0xffff_f000);
    let lo = fused(s, half + r, f - hi - half);
    let k = k as f32;
    let y = fused(k, LOG10_2_LO, (lo + hi) * IVLN10_LO);
    let y = fused(lo, IVLN10_HI, y);
    let y = fused(hi, IVLN10_HI, y);
    fused(k, LOG10_2_HI, y)
}

/// A whole number, and if so an odd one? For the bits of a finite float that is not zero.
#[derive(PartialEq)]
enum Whole {
    No,
    Odd,
    Even,
}

fn whole(bits: u32) -> Whole {
    match bits >> 23 & 0xff {
        ..0x7f => Whole::No,
        0x97.. => Whole::Even,
        e => {
            let one = 1 << (0x96 - e);
            if bits & (one - 1) != 0 {
                Whole::No
            } else if bits & one != 0 {
                Whole::Odd
            } else {
                Whole::Even
            }
        }
    }
}

fn zero_inf_nan(bits: u32) -> bool {
    (bits << 1).wrapping_sub(1) >= 0xfeff_ffff
}

pub fn powf(x: f32, y: f32) -> f32 {
    let (mut ix, iy) = (x.to_bits(), y.to_bits());
    let mut negative = false;
    if !(0x0080_0000..0x7f80_0000).contains(&ix) || zero_inf_nan(iy) {
        if zero_inf_nan(iy) {
            if iy << 1 == 0 || ix == 0x3f80_0000 {
                return 1.0;
            }
            if x.is_nan() || y.is_nan() {
                return x + y;
            }
            if ix << 1 == 0x3f80_0000 << 1 {
                return 1.0;
            }
            return if (ix << 1 < 0x3f80_0000 << 1) == (iy >> 31 == 0) {
                0.0
            } else {
                y * y
            };
        }
        if zero_inf_nan(ix) {
            let mut x2 = x * x;
            if ix >> 31 != 0 && whole(iy) == Whole::Odd {
                x2 = -x2;
            }
            return if iy >> 31 != 0 { 1.0 / x2 } else { x2 };
        }
        if ix >> 31 != 0 {
            match whole(iy) {
                Whole::No => return (x - x) / (x - x),
                Whole::Odd => negative = true,
                Whole::Even => {}
            }
            ix &= 0x7fff_ffff;
        }
        if ix < 0x0080_0000 {
            ix = ((x * 8_388_608.0).to_bits() & 0x7fff_ffff).wrapping_sub(23 << 23);
        }
    }
    let y_log = f64::from(y) * log2_near(ix);
    // |y log2(x)| >= 126
    if y_log.to_bits() >> 47 & 0xffff >= 126f64.to_bits() >> 47 {
        if y_log > f(0x405f_ffff_ffd1_d571) {
            return out_of_range(negative, true);
        }
        if y_log <= -150.0 {
            return out_of_range(negative, false);
        }
    }
    let kd = y_log + EXPF_SHIFT_SCALED;
    let k = kd.to_bits();
    let r = y_log - (kd - EXPF_SHIFT_SCALED);
    exp2_near(r, k, k.wrapping_add(u64::from(negative) << 16), &EXPF_POLY)
}

fn log2_near(ix: u32) -> f64 {
    let tmp = ix.wrapping_sub(0x3f33_0000);
    let [invc, logc] = POWF_LOG2[(tmp >> 19) as usize % 16];
    let top = tmp & 0xff80_0000;
    let z = f64::from(f32::from_bits(ix.wrapping_sub(top)));
    let k = top as i32 >> 23;
    let a = &POWF_LOG2_POLY;
    let r = fused(z, invc, -1.0);
    let y0 = logc + f64::from(k);
    let r2 = r * r;
    let y = fused(a[0], r, a[1]);
    let p = fused(a[2], r, a[3]);
    let r4 = r2 * r2;
    let q = fused(a[4], r, y0);
    let q = fused(p, r2, q);
    fused(y, r4, q)
}

pub fn fmodf(x: f32, y: f32) -> f32 {
    let (mut ux, mut uy) = (x.to_bits(), y.to_bits());
    let mut ex = (ux >> 23 & 0xff) as i32;
    let mut ey = (uy >> 23 & 0xff) as i32;
    if uy << 1 == 0 || y.is_nan() || ex == 0xff {
        return (x * y) / (x * y);
    }
    if ux << 1 <= uy << 1 {
        return if ux << 1 == uy << 1 { 0.0 * x } else { x };
    }
    let sign = ux & 0x8000_0000;
    normalize(&mut ux, &mut ex);
    normalize(&mut uy, &mut ey);
    while ex > ey {
        if ux >= uy {
            ux -= uy;
            if ux == 0 {
                return 0.0 * x;
            }
        }
        ux <<= 1;
        ex -= 1;
    }
    if ux >= uy {
        ux -= uy;
        if ux == 0 {
            return 0.0 * x;
        }
    }
    let up = ux.leading_zeros() as i32 - 8;
    ux <<= up;
    ex -= up;
    let size = if ex > 0 {
        (ux - 0x0080_0000) | ((ex as u32) << 23)
    } else {
        ux >> (1 - ex)
    };
    f32::from_bits(size | sign)
}

/// Leaves only the fraction, with its leading one at bit 23. Very small numbers get an exponent below 1.
fn normalize(bits: &mut u32, exponent: &mut i32) {
    *bits &= 0x007f_ffff;
    if *exponent == 0 {
        let up = bits.leading_zeros() as i32 - 8;
        *bits <<= up;
        *exponent = 1 - up;
    } else {
        *bits |= 0x0080_0000;
    }
}

/// musl's Arm version of this is one instruction, and so is ours. The same goes for `floorf` and `sqrtf`.
pub fn ceilf(x: f32) -> f32 {
    x.ceil()
}
pub fn floorf(x: f32) -> f32 {
    x.floor()
}
pub fn sqrtf(x: f32) -> f32 {
    x.sqrt()
}
