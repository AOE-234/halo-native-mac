//! How far an angle is past the last quarter turn. Ported from musl 1.2.3, `src/math/__rem_pio2{,f,_large}.c`.
//! Copyright (C) 1993 by Sun Microsystems, Inc. See `LICENSE-musl`.
use crate::{double::ldexp, fused};

const fn f(bits: u64) -> f64 {
    f64::from_bits(bits)
}

/// 1.5 * 2^52: adding and subtracting it rounds to a whole number.
const TO_WHOLE: f64 = f(0x4338_0000_0000_0000);
const TWO_BY_PI: f64 = f(0x3fe4_5f30_6dc9_c883);
const TWO_24: f64 = 16_777_216.0;
const TWO_M24: f64 = 1.0 / TWO_24;

/// The number of quarter turns, of which only the last bits count, and the rest. For |x| > pi/4, but not infinity.
pub(crate) fn rem_pio2f(x: f32) -> (i32, f64) {
    const PIO2_1: f64 = f(0x3ff9_21fb_5000_0000);
    const PIO2_1T: f64 = f(0x3e51_10b4_611a_6263);
    const PIO4: f64 = f(0x3fe9_21fb_6000_0000);
    let ix = x.to_bits() & 0x7fff_ffff;
    if ix < 0x4dc9_0fdb {
        let x = f64::from(x);
        let rest = |turns: f64| fused(-turns, PIO2_1T, fused(-turns, PIO2_1, x));
        let turns = fused(x, TWO_BY_PI, TO_WHOLE) - TO_WHOLE;
        let y = rest(turns);
        if y < -PIO4 {
            return (turns as i32 - 1, rest(turns - 1.0));
        }
        if y > PIO4 {
            return (turns as i32 + 1, rest(turns + 1.0));
        }
        return (turns as i32, y);
    }
    // |x| as a whole number of 24 bits, times 2^e0
    let e0 = (ix >> 23) as i32 - (0x7f + 23);
    let whole = f32::from_bits(ix - ((e0 as u32) << 23));
    let (n, [y, _]) = rem_pio2_large(&[f64::from(whole)], e0, false);
    if x.is_sign_negative() {
        (-n, -y)
    } else {
        (n, y)
    }
}

/// The same for a double. The rest is the sum of the two numbers. For |x| > pi/4, but not infinity.
pub(crate) fn rem_pio2(x: f64) -> (i32, [f64; 2]) {
    const PIO2_1: f64 = f(0x3ff9_21fb_5440_0000);
    const PIO2_1T: f64 = f(0x3dd0_b461_1a62_6331);
    let negative = x.is_sign_negative();
    let ix = (x.to_bits() >> 32) as u32 & 0x7fff_ffff;
    // Up to 9/4 pi in one step, except close to a quarter turn, where too many digits cancel.
    let turns = match ix {
        0x4009_21fb | 0x3ff9_21fb | 0x4012_d97c | 0x4019_21fb => 0.0,
        ..=0x4002_d97c => 1.0,
        0x4002_d97d..=0x400f_6a7a => 2.0,
        0x400f_6a7b..=0x4015_fdbc => 3.0,
        0x4015_fdbd..=0x401c_463b => 4.0,
        _ => 0.0,
    };
    if turns != 0.0 {
        let turns = if negative { -turns } else { turns };
        let z = fused(-turns, PIO2_1, x);
        let y = fused(-turns, PIO2_1T, z);
        return (turns as i32, [y, fused(-turns, PIO2_1T, z - y)]);
    }
    if ix < 0x4139_21fb {
        return medium(x, ix);
    }
    // |x| in three pieces of 24 bits, times 2^e0
    let mut z = f(x.to_bits() & (u64::MAX >> 12) | (0x3ff + 23) << 52);
    let mut pieces = [0.0; 3];
    for piece in &mut pieces[..2] {
        *piece = f64::from(z as i32);
        z = (z - *piece) * TWO_24;
    }
    pieces[2] = z;
    let count = pieces
        .iter()
        .rposition(|&p| p != 0.0)
        .map_or(1, |last| last + 1);
    let (n, [a, b]) = rem_pio2_large(&pieces[..count], (ix >> 20) as i32 - (0x3ff + 23), true);
    if negative {
        (-n, [-a, -b])
    } else {
        (n, [a, b])
    }
}

fn medium(x: f64, ix: u32) -> (i32, [f64; 2]) {
    const PIO4: f64 = f(0x3fe9_21fb_5444_2d18);
    const PIO2_1: f64 = f(0x3ff9_21fb_5440_0000);
    const PIO2_1T: f64 = f(0x3dd0_b461_1a62_6331);
    const PIO2_2: f64 = f(0x3dd0_b461_1a60_0000);
    const PIO2_2T: f64 = f(0x3ba3_198a_2e03_7073);
    const PIO2_3: f64 = f(0x3ba3_198a_2e00_0000);
    const PIO2_3T: f64 = f(0x397b_839a_2520_49c1);
    let first = |turns: f64| (fused(-turns, PIO2_1, x), turns * PIO2_1T);
    let mut turns = fused(x, TWO_BY_PI, TO_WHOLE) - TO_WHOLE;
    let (mut r, mut w) = first(turns);
    if r - w < -PIO4 {
        turns -= 1.0;
        (r, w) = first(turns);
    } else if r - w > PIO4 {
        turns += 1.0;
        (r, w) = first(turns);
    }
    let mut y = r - w;
    // The more digits have cancelled, the more of pi is needed.
    let lost = |y: f64| (ix >> 20) as i32 - (y.to_bits() >> 52 & 0x7ff) as i32;
    for (enough, part, tail) in [(16, PIO2_2, PIO2_2T), (49, PIO2_3, PIO2_3T)] {
        if lost(y) <= enough {
            break;
        }
        let t = r;
        w = turns * part;
        r = t - w;
        w = fused(turns, tail, -((t - r) - w));
        y = r - w;
    }
    (turns as i32, [y, (r - y) - w])
}

/// 2/pi in pieces of 24 bits.
static TWO_BY_PI_BITS: [i32; 66] = [
    0xa2f983, 0x6e4e44, 0x1529fc, 0x2757d1, 0xf534dd, 0xc0db62, 0x95993c, 0x439041, 0xfe5163,
    0xabdebb, 0xc561b7, 0x246e3a, 0x424dd2, 0xe00649, 0x2eea09, 0xd1921c, 0xfe1deb, 0x1cb129,
    0xa73ee8, 0x8235f5, 0x2ebb44, 0x84e99c, 0x7026b4, 0x5f7e41, 0x3991d6, 0x398353, 0x39f49c,
    0x845f8b, 0xbdf928, 0x3b1ff8, 0x97ffde, 0x05980f, 0xef2f11, 0x8b5a0a, 0x6d1f6d, 0x367ecf,
    0x27cb09, 0xb74f46, 0x3f669e, 0x5fea2d, 0x7527ba, 0xc7ebe5, 0xf17b3d, 0x0739f7, 0x8a5292,
    0xea6bfb, 0x5fb11f, 0x8d5d08, 0x560330, 0x46fc7b, 0x6babf0, 0xcfbc20, 0x9af436, 0x1da9e3,
    0x91615e, 0xe61b08, 0x659985, 0x5f14a0, 0x68408d, 0xffd880, 0x4d7327, 0x310606, 0x1556ca,
    0x73a8c9, 0x60e27b, 0xc08c6b,
];

/// pi/2 in pieces of 24 bits.
const PIO2: [f64; 8] = [
    f(0x3ff9_21fb_4000_0000),
    f(0x3e74_442d_0000_0000),
    f(0x3cf8_4698_8000_0000),
    f(0x3b78_cc51_6000_0000),
    f(0x39f0_1b83_8000_0000),
    f(0x387a_2520_4000_0000),
    f(0x36e3_8222_8000_0000),
    f(0x3569_f31d_0000_0000),
];

/// For angles so large that 2/pi itself has to be long. `x` holds 24 bits of the angle in each number, times 2^`e0`.
/// The answer is good to 24 bits, or to 53 plus a second number if `double`.
fn rem_pio2_large(x: &[f64], e0: i32, double: bool) -> (i32, [f64; 2]) {
    let jk = if double { 4 } else { 3 };
    let jx = x.len() - 1;
    let jv = ((e0 - 3) / 24).max(0) as usize;
    let mut q0 = e0 - 24 * (jv as i32 + 1);

    let mut bits = [0.0; 20];
    for (i, b) in bits[..=jx + jk].iter_mut().enumerate() {
        *b = if jv + i < jx {
            0.0
        } else {
            f64::from(TWO_BY_PI_BITS[jv + i - jx])
        };
    }
    let product = |bits: &[f64; 20], i: usize| {
        (0..=jx).fold(0.0, |sum, j| fused(x[j], bits[jx + i - j], sum))
    };
    let mut q = [0.0; 20];
    for (i, q) in q[..=jk].iter_mut().enumerate() {
        *q = product(&bits, i);
    }

    let mut iq = [0i32; 20];
    let mut jz = jk;
    let (mut n, mut z, mut ih);
    loop {
        // q in whole numbers of 24 bits, the last first
        z = q[jz];
        for i in 0..jz {
            let high = f64::from((TWO_M24 * z) as i32);
            iq[i] = fused(-TWO_24, high, z) as i32;
            z = q[jz - 1 - i] + high;
        }
        z = ldexp(z, q0);
        z = fused(-8.0, (z * 0.125).floor(), z);
        n = z as i32;
        z -= f64::from(n);
        ih = 0;
        if q0 > 0 {
            let i = iq[jz - 1] >> (24 - q0);
            n += i;
            iq[jz - 1] -= i << (24 - q0);
            ih = iq[jz - 1] >> (23 - q0);
        } else if q0 == 0 {
            ih = iq[jz - 1] >> 23;
        } else if z >= 0.5 {
            ih = 2;
        }
        if ih > 0 {
            // more than half a quarter turn: take it from the next one
            n += 1;
            let mut carry = false;
            for i in &mut iq[..jz] {
                if carry {
                    *i = 0xff_ffff - *i;
                } else if *i != 0 {
                    carry = true;
                    *i = 0x100_0000 - *i;
                }
            }
            match q0 {
                1 => iq[jz - 1] &= 0x7f_ffff,
                2 => iq[jz - 1] &= 0x3f_ffff,
                _ => {}
            }
            if ih == 2 {
                z = 1.0 - z;
                if carry {
                    z -= ldexp(1.0, q0);
                }
            }
        }
        if z != 0.0 || iq[jk..jz].iter().any(|&i| i != 0) {
            break;
        }
        // everything cancelled: go on with more of 2/pi
        let mut more = 1;
        while iq[jk - more] == 0 {
            more += 1;
        }
        for i in jz + 1..=jz + more {
            bits[jx + i] = f64::from(TWO_BY_PI_BITS[jv + i]);
            q[i] = product(&bits, i);
        }
        jz += more;
    }

    if z == 0.0 {
        jz -= 1;
        q0 -= 24;
        while iq[jz] == 0 {
            jz -= 1;
            q0 -= 24;
        }
    } else {
        z = ldexp(z, -q0);
        if z >= TWO_24 {
            let high = f64::from((TWO_M24 * z) as i32);
            iq[jz] = fused(-TWO_24, high, z) as i32;
            jz += 1;
            q0 += 24;
            iq[jz] = high as i32;
        } else {
            iq[jz] = z as i32;
        }
    }

    // back to floating point, and times pi/2
    let mut unit = ldexp(1.0, q0);
    for i in (0..=jz).rev() {
        q[i] = unit * f64::from(iq[i]);
        unit *= TWO_M24;
    }
    let mut fq = [0.0; 20];
    for i in (0..=jz).rev() {
        fq[jz - i] = (0..=jk.min(jz - i)).fold(0.0, |sum, k| fused(PIO2[k], q[i + k], sum));
    }
    let sum = fq[..=jz].iter().rev().fold(0.0, |sum, v| sum + v);
    let rest = if double {
        fq[1..=jz].iter().fold(fq[0] - sum, |sum, v| sum + v)
    } else {
        0.0
    };
    (n & 7, if ih == 0 { [sum, rest] } else { [-sum, -rest] })
}
