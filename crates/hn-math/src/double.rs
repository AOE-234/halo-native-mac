//! The functions on 64-bit floats. Ported from musl 1.2.3, `src/math/*.c`.
//!
//! sin: Copyright (C) 1993 by Sun Microsystems, Inc. log, pow: Copyright (c) 2018, Arm Limited.
//! The others: Rich Felker and others. See `LICENSE-musl`.
// x - x and the like are musl's way to make a not-a-number out of an infinity, and to pass one on.
#![allow(clippy::eq_op)]
use crate::{fused, reduce::rem_pio2, tables::*};

const fn f(bits: u64) -> f64 {
    f64::from_bits(bits)
}

const TWO_52: f64 = 4_503_599_627_370_496.0;

/// sin(x + y) on [-pi/4, pi/4], where y is the part of the angle that did not fit in x.
fn sin_near(x: f64, y: f64) -> f64 {
    let z = x * x;
    let w = z * z;
    let start = fused(
        z,
        fused(z, f(0x3ec7_1de3_57b1_fe7d), f(0xbf2a_01a0_19c1_61d5)),
        f(0x3f81_1111_1110_f8a6),
    );
    let r = fused(
        z * w,
        fused(z, f(0x3de5_d93a_5acf_d57c), f(0xbe5a_e5e6_8a2b_9ceb)),
        start,
    );
    let v = z * x;
    x - fused(-v, S1, fused(z, fused(0.5, y, -(v * r)), -y))
}
const S1: f64 = f(0xbfc5_5555_5555_5549);

/// The same when there is no y.
fn sin_alone(x: f64) -> f64 {
    let z = x * x;
    let w = z * z;
    let start = fused(
        z,
        fused(z, f(0x3ec7_1de3_57b1_fe7d), f(0xbf2a_01a0_19c1_61d5)),
        f(0x3f81_1111_1110_f8a6),
    );
    let r = fused(
        z * w,
        fused(z, f(0x3de5_d93a_5acf_d57c), f(0xbe5a_e5e6_8a2b_9ceb)),
        start,
    );
    let v = z * x;
    fused(v, fused(z, r, S1), x)
}

fn cos_near(x: f64, y: f64) -> f64 {
    let z = x * x;
    let w = z * z;
    let start = fused(
        z,
        fused(z, f(0x3efa_01a0_19cb_1590), f(0xbf56_c16c_16c1_5177)),
        f(0x3fa5_5555_5555_554c),
    );
    let end = fused(
        z,
        fused(z, f(0xbda8_fae9_be88_38d4), f(0x3e21_ee9e_bdb4_b1c4)),
        f(0xbe92_7e4f_809c_52ad),
    );
    let r = fused(z, start, w * w * end);
    let half = 0.5 * z;
    let w = 1.0 - half;
    w + (((1.0 - w) - half) + fused(z, r, -(x * y)))
}

pub fn sin(x: f64) -> f64 {
    match (x.to_bits() >> 32) as u32 & 0x7fff_ffff {
        0..0x3e50_0000 => x,
        0x3e50_0000..=0x3fe9_21fb => sin_alone(x),
        0x7ff0_0000.. => x - x,
        _ => {
            let (n, [a, b]) = rem_pio2(x);
            match n & 3 {
                0 => sin_near(a, b),
                1 => cos_near(a, b),
                2 => -sin_near(a, b),
                _ => -cos_near(a, b),
            }
        }
    }
}

pub fn log(x: f64) -> f64 {
    let mut ix = x.to_bits();
    // 1 - 2^-4 up to 1 + 1.03515625 * 2^-4
    if (0x3fee_0000_0000_0000..0x3ff1_0900_0000_0000).contains(&ix) {
        if ix == 1f64.to_bits() {
            return 0.0;
        }
        return log_near_1(x - 1.0);
    }
    let top = (ix >> 48) as u32;
    if !(0x0010..0x7ff0).contains(&top) {
        if ix << 1 == 0 {
            return f64::NEG_INFINITY;
        }
        if x == f64::INFINITY {
            return x;
        }
        if top >= 0x7ff0 {
            return (x - x) / (x - x);
        }
        ix = (x * TWO_52).to_bits().wrapping_sub(52 << 52);
    }
    let tmp = ix.wrapping_sub(0x3fe6_0000_0000_0000);
    let [invc, logc] = LOG[(tmp >> 45) as usize % 128];
    let k = (tmp as i64 >> 52) as f64;
    let z = f(ix.wrapping_sub(tmp & 0xfff << 52));
    let a = &LOG_POLY;
    let r = fused(z, invc, -1.0);
    let w = fused(k, LN2_HI, logc);
    let hi = w + r;
    let lo = fused(k, LN2_LO, w - hi + r);
    let r2 = r * r;
    let poly = fused(r2, fused(r, a[4], a[3]), fused(r, a[2], a[1]));
    fused(r * r2, poly, fused(r2, a[0], lo)) + hi
}

/// log(1 + r)
fn log_near_1(r: f64) -> f64 {
    let b = &LOG_POLY1;
    let r2 = r * r;
    let r3 = r * r2;
    let c = fused(r3, b[10], fused(r2, b[9], fused(r, b[8], b[7])));
    let c = fused(r3, c, fused(r2, b[6], fused(r, b[5], b[4])));
    let y = r3 * fused(r3, c, fused(r2, b[3], fused(r, b[2], b[1])));
    let w = r * 134_217_728.0;
    let rhi = r + w - w;
    let rlo = r - rhi;
    let w = rhi * rhi * b[0];
    let hi = r + w;
    let lo = fused(b[0] * rlo, rhi + r, r - hi + w);
    y + lo + hi
}

/// log(x) as a sum of two numbers. `ix` holds the bits of x, with a negative exponent if x was very small.
fn log_two_parts(ix: u64) -> (f64, f64) {
    let tmp = ix.wrapping_sub(0x3fe6_9555_0000_0000);
    let [invc, logc, tail] = POW_LOG[(tmp >> 45) as usize % 128];
    let k = (tmp as i64 >> 52) as f64;
    let z = f(ix.wrapping_sub(tmp & 0xfff << 52));
    let a = &POW_LOG_POLY;
    let r = fused(z, invc, -1.0);
    let t1 = fused(k, LN2_HI, logc);
    let t2 = t1 + r;
    let lo1 = fused(k, LN2_LO, tail);
    let lo2 = t1 - t2 + r;
    let ar = a[0] * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let hi = t2 + ar2;
    let lo3 = fused(ar, r, -ar2);
    let lo4 = t2 - hi + ar2;
    let p = fused(ar2, fused(r, a[6], a[5]), fused(r, a[4], a[3]));
    let p = ar3 * fused(ar2, p, fused(r, a[2], a[1]));
    let lo = lo1 + lo2 + lo3 + lo4 + p;
    let y = hi + lo;
    (y, hi - y + lo)
}

/// A result too large (`true`) or too small for a double.
fn out_of_range(negative: bool, large: bool) -> f64 {
    let end = if large { f64::INFINITY } else { 0.0 };
    if negative { -end } else { end }
}

/// exp(x + tail), with a minus sign if `negative`.
fn exp_two_parts(x: f64, x_tail: f64, negative: bool) -> f64 {
    let size = (x.to_bits() >> 52) as u32 & 0x7ff;
    // Outside 2^-54 to 512
    if size < 0x3c9 {
        return if negative { -(1.0 + x) } else { 1.0 + x };
    }
    if size >= 0x409 {
        return out_of_range(negative, x > 0.0);
    }
    // Not fused: in the C these are two statements.
    let kd = EXP_INV_LN2_N * x + EXP_SHIFT;
    let k = kd.to_bits();
    let kd = kd - EXP_SHIFT;
    let r = fused(kd, EXP_NEG_LN2_LO_N, fused(kd, EXP_NEG_LN2_HI_N, x)) + x_tail;
    let [tail, bits] = EXP[(k % 128) as usize];
    let scale = bits.wrapping_add(k.wrapping_add(u64::from(negative) << 18) << 45);
    let c = &EXP_POLY;
    let r2 = r * r;
    let sum = fused(r2, fused(r, c[1], c[0]), f(tail) + r);
    let sum = fused(r2 * r2, fused(r, c[3], c[2]), sum);
    if size >= 0x408 {
        return scale_carefully(sum, scale, k);
    }
    fused(f(scale), sum, f(scale))
}

/// scale * (1 + t), where `scale` may be too large or too small for a double on its own.
fn scale_carefully(t: f64, scale: u64, k: u64) -> f64 {
    if k & 0x8000_0000 == 0 {
        let scale = f(scale.wrapping_sub(1009 << 52));
        return f(0x7f00_0000_0000_0000) * fused(scale, t, scale);
    }
    let bits = scale.wrapping_add(1022 << 52);
    let scale = f(bits);
    let mut y = fused(scale, t, scale);
    if y.abs() < 1.0 {
        // The result has fewer digits, so round once, to exactly those.
        let one = if y < 0.0 { -1.0 } else { 1.0 };
        let lo = fused(scale, t, scale - y);
        let hi = one + y;
        let lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = f(bits & 1 << 63);
        }
    }
    f64::MIN_POSITIVE * y
}

/// A whole number, and if so an odd one? For the bits of a finite double that is not zero.
#[derive(PartialEq)]
enum Whole {
    No,
    Odd,
    Even,
}

fn whole(bits: u64) -> Whole {
    match bits >> 52 & 0x7ff {
        ..0x3ff => Whole::No,
        0x434.. => Whole::Even,
        e => {
            let one = 1 << (0x433 - e);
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

fn zero_inf_nan(bits: u64) -> bool {
    (bits << 1).wrapping_sub(1) >= 0xffdf_ffff_ffff_ffff
}

pub fn pow(x: f64, y: f64) -> f64 {
    const ONE: u64 = 1f64.to_bits();
    let (mut ix, iy) = (x.to_bits(), y.to_bits());
    let mut negative = false;
    let y_size = (iy >> 52) as u32 & 0x7ff;
    let y_ordinary = (0x3be..0x43e).contains(&y_size);
    if !(0x001..0x7ff).contains(&(ix >> 52)) || !y_ordinary {
        if zero_inf_nan(iy) {
            if iy << 1 == 0 || ix == ONE {
                return 1.0;
            }
            if x.is_nan() || y.is_nan() {
                return x + y;
            }
            if ix << 1 == ONE << 1 {
                return 1.0;
            }
            return if (ix << 1 < ONE << 1) == (iy >> 63 == 0) {
                0.0
            } else {
                y * y
            };
        }
        if zero_inf_nan(ix) {
            let mut x2 = x * x;
            if ix >> 63 != 0 && whole(iy) == Whole::Odd {
                x2 = -x2;
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        if ix >> 63 != 0 {
            match whole(iy) {
                Whole::No => return (x - x) / (x - x),
                Whole::Odd => negative = true,
                Whole::Even => {}
            }
            ix &= u64::MAX >> 1;
        }
        if !y_ordinary {
            if ix == ONE {
                return 1.0;
            }
            if y_size < 0x3be {
                return if ix > ONE { 1.0 + y } else { 1.0 - y };
            }
            return out_of_range(false, (ix > ONE) == (iy >> 63 == 0));
        }
        if ix >> 52 == 0 {
            ix = ((x * TWO_52).to_bits() & (u64::MAX >> 1)).wrapping_sub(52 << 52);
        }
    }
    let (hi, lo) = log_two_parts(ix);
    let high = y * hi;
    let low = fused(y, lo, fused(y, hi, -high));
    exp_two_parts(high, low, negative)
}

pub fn fmod(x: f64, y: f64) -> f64 {
    let (mut ux, mut uy) = (x.to_bits(), y.to_bits());
    let mut ex = (ux >> 52 & 0x7ff) as i32;
    let mut ey = (uy >> 52 & 0x7ff) as i32;
    if uy << 1 == 0 || y.is_nan() || ex == 0x7ff {
        return (x * y) / (x * y);
    }
    if ux << 1 <= uy << 1 {
        return if ux << 1 == uy << 1 { 0.0 * x } else { x };
    }
    let sign = ux & 1 << 63;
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
    let up = ux.leading_zeros() as i32 - 11;
    ux <<= up;
    ex -= up;
    let size = if ex > 0 {
        (ux - (1 << 52)) | ((ex as u64) << 52)
    } else {
        ux >> (1 - ex)
    };
    f(size | sign)
}

/// Leaves only the fraction, with its leading one at bit 52. Very small numbers get an exponent below 1.
fn normalize(bits: &mut u64, exponent: &mut i32) {
    *bits &= u64::MAX >> 12;
    if *exponent == 0 {
        let up = bits.leading_zeros() as i32 - 11;
        *bits <<= up;
        *exponent = 1 - up;
    } else {
        *bits |= 1 << 52;
    }
}

/// x * 2^n, rounded once.
pub fn ldexp(x: f64, n: i32) -> f64 {
    const UP: f64 = f(0x7fe0_0000_0000_0000); // 2^1023
    const DOWN: f64 = f(0x0360_0000_0000_0000); // 2^-969
    let (mut y, mut n) = (x, n);
    if n > 1023 {
        y *= UP;
        n -= 1023;
        if n > 1023 {
            y *= UP;
            n = (n - 1023).min(1023);
        }
    } else if n < -1022 {
        y *= DOWN;
        n += 969;
        if n < -1022 {
            y *= DOWN;
            n = (n + 969).max(-1022);
        }
    }
    y * f(((0x3ff + n) as u64) << 52)
}

/// musl's Arm version of this is one instruction, and so is ours. The same goes for `sqrt`.
pub fn floor(x: f64) -> f64 {
    x.floor()
}
pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}
