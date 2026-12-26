//! The engine's blend modes as it packs them (34d8f4), and its separate choice for alpha (34dcd4).
use hn_abi::pipeline::{Blend, BlendTarget};

pub const OPAQUE: u8 = 0;
pub const ADD: u8 = 1;
pub const MULTIPLY: u8 = 2;
pub const ALPHA: u8 = 3;
pub const DOUBLE_MULTIPLY: u8 = 4;
pub const PRE_MULTIPLIED: u8 = 5;
pub const ADD_BY_ALPHA: u8 = 9;
pub const INVERSE_ALPHA: u8 = 10;
pub const SHADOW_MASK: u8 = 13;
pub const OVERDRAW: u8 = 15;
/// ALPHA for the colour; of the alphas the larger one stays.
pub const HOLOGRAM_OVER: u8 = 22;
/// As good as OPAQUE, and a number of its own: a material that cuts holes has it.
pub const UNBLENDED: u8 = 23;
/// How many modes there are; a material can name the first 17 and 23.
pub const COUNT: u8 = 25;

/// Five bits each for source, destination; three for the operation; the same for alpha; the write mask.
const MODES: [u32; COUNT as usize] = [
    OFF,
    0x3c88_4442,
    0x3c84_e429,
    0x3c98_a4c5,
    0x3c99_c469,
    0x3c98_44c2,
    0x3e88_5442,
    0x3c98_44c2,
    0x3c88_e447,
    0x3c88_a445,
    0x3c94_c4a6,
    0x3c85_c422,
    0x3c85_c422,
    0x3e08_5042,
    0x3cbd_c5ee,
    0x3c94_44a2,
    0x3c88_e449,
    0x3e08_5042,
    0x3d88_4c42,
    0x3e9c_4448,
    0x3c84_2447,
    0x3c84_4422,
    0x3e88_44c5,
    OFF,
    0x3c88_4442,
];
/// Exactly this value means blending is off.
const OFF: u32 = 0x3c84_4422;
/// The alpha half of each choice but 0, which leaves alpha to the blend mode.
const ALPHA_HALF: [u32; 6] = [
    0,
    0x0084_4000,
    0x0088_4000,
    0x0084_e000,
    0x0098_2000,
    0x0099_c000,
];
#[cfg(test)]
pub const ALPHA_CHOICES: u8 = ALPHA_HALF.len() as u8;
/// What DOUBLE_MULTIPLY gives the second target.
const NORMALS: u32 = 0x0098_a4c5;
const COLOUR: u32 = 0x1fff;
const FACTORS: u32 = 0x03ff_ffff;

/// The first mode that is the same to Direct3D, so that a pipeline is listed once. `OPAQUE` for [`UNBLENDED`], for one.
pub fn plain(mode: u8) -> u8 {
    let own = MODES[usize::from(mode)];
    // DOUBLE_MULTIPLY is more than its number, and no other mode has that number.
    (0..mode)
        .find(|&m| MODES[usize::from(m)] == own)
        .unwrap_or(mode)
}

/// The blend state for a mode, the engine's choice for alpha and the write masks of the first four targets.
///
/// `after_double`: while a choice for alpha is on, a mode sets only the colour half. What DOUBLE_MULTIPLY gave the second
/// target for alpha therefore stays through the decals after it.
pub fn blend(mode: u8, alpha: u8, masks: [u8; 4], after_double: bool) -> Blend {
    let mut keys = [MODES[usize::from(mode)]; 4];
    if alpha != 0 {
        keys = keys.map(|k| k & COLOUR | ALPHA_HALF[usize::from(alpha)]);
    }
    if mode == DOUBLE_MULTIPLY {
        // A mode for the colour and normal targets: the normals are mixed, not multiplied. The last two targets keep
        // what was set before; no rule here draws to them with it.
        // It makes its own choice for alpha.
        keys[0] = MODES[usize::from(mode)];
        keys[1] = NORMALS;
    } else if after_double && alpha != 0 {
        keys[1] = keys[1] & COLOUR | NORMALS & !COLOUR;
    }
    let keys: Vec<u32> = keys
        .iter()
        .zip(masks)
        .map(|(k, m)| k & FACTORS | u32::from(m) << 26)
        .collect();
    let independent = keys.iter().any(|&k| k != keys[0]);
    let targets = if independent {
        // Direct3D has eight; the engine leaves the last four at "off".
        keys.into_iter().chain([OFF; 4]).map(unpack).collect()
    } else {
        vec![unpack(keys[0])]
    };
    Blend {
        alpha_to_coverage: false,
        independent,
        targets,
    }
}

fn unpack(key: u32) -> BlendTarget {
    BlendTarget {
        enable: key != OFF,
        src: key & 31,
        dst: key >> 5 & 31,
        op: key >> 10 & 7,
        src_alpha: key >> 13 & 31,
        dst_alpha: key >> 18 & 31,
        op_alpha: key >> 23 & 7,
        write_mask: key >> 26 & 15,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(b: &BlendTarget) -> [u32; 7] {
        [
            b.src,
            b.dst,
            b.op,
            b.src_alpha,
            b.dst_alpha,
            b.op_alpha,
            b.write_mask,
        ]
    }

    #[test]
    fn modes_unpack() {
        let off = blend(OPAQUE, 0, [15; 4], false);
        assert!(!off.independent && off.targets.len() == 1 && !off.targets[0].enable);
        assert_eq!(all(&off.targets[0]), [2, 1, 1, 2, 1, 1, 15]);
        assert_eq!(
            all(&blend(ALPHA, 0, [15; 4], false).targets[0]),
            [5, 6, 1, 5, 6, 1, 15]
        );
        assert_eq!(
            all(&blend(ADD, 1, [15; 4], false).targets[0]),
            [2, 2, 1, 2, 1, 1, 15]
        );
        assert_eq!(
            all(&blend(INVERSE_ALPHA, 0, [7; 4], false).targets[0]),
            [6, 5, 1, 6, 5, 1, 7]
        );
    }

    #[test]
    fn a_smaller_mask_turns_off_into_a_blend_that_changes_nothing() {
        let b = blend(OPAQUE, 0, [0, 15, 15, 15], false);
        assert!(
            b.independent && b.targets.len() == 8 && b.targets[0].enable && !b.targets[1].enable
        );
        assert_eq!(all(&b.targets[0]), [2, 1, 1, 2, 1, 1, 0]);
    }

    #[test]
    fn decals_multiply_colours_and_mix_normals() {
        let b = blend(DOUBLE_MULTIPLY, 5, [7, 3, 15, 15], false);
        assert_eq!(all(&b.targets[0])[..3], [9, 3, 1]);
        assert_eq!(all(&b.targets[1]), [5, 6, 1, 5, 6, 1, 3]);
    }

    #[test]
    fn a_decal_after_one_that_multiplies_twice_keeps_its_alpha_for_the_normals() {
        let b = blend(MULTIPLY, 5, [7, 3, 15, 15], true);
        assert_eq!(all(&b.targets[0]), [9, 1, 1, 14, 6, 1, 7]);
        assert_eq!(all(&b.targets[1]), [9, 1, 1, 5, 6, 1, 3]);
        assert_eq!(
            blend(DOUBLE_MULTIPLY, 5, [7, 3, 15, 15], true),
            blend(DOUBLE_MULTIPLY, 5, [7, 3, 15, 15], false)
        );
    }

    #[test]
    fn every_mode_is_one_that_direct3d_takes() {
        for mode in 0..COUNT {
            for alpha in 0..ALPHA_CHOICES {
                for t in blend(mode, alpha, [7, 3, 15, 15], false).targets {
                    let factor = |f: u32| (1..=11).contains(&f) || (14..=19).contains(&f);
                    assert!(
                        [t.src, t.dst, t.src_alpha, t.dst_alpha]
                            .into_iter()
                            .all(factor),
                        "{mode} {alpha}"
                    );
                    assert!(
                        (1..=5).contains(&t.op) && (1..=5).contains(&t.op_alpha),
                        "{mode} {alpha}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_mode_with_two_numbers_is_listed_under_the_first() {
        assert_eq!([plain(UNBLENDED), plain(OPAQUE)], [OPAQUE; 2]);
        assert_eq!(plain(DOUBLE_MULTIPLY), DOUBLE_MULTIPLY);
        for mode in 0..COUNT {
            for alpha in 0..ALPHA_CHOICES {
                for masks in [[15; 4], [7, 15, 15, 15]] {
                    let of = |m| blend(m, alpha, masks, false);
                    assert_eq!(of(mode), of(plain(mode)), "{mode}");
                }
            }
        }
    }
}
