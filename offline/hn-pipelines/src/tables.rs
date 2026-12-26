//! What the engine keeps in tables of its own, not in the maps: vertex layouts, blend modes, depth and stencil modes.
//! Each was read from halo3.dll; the offset of the function or table is given with it.
use hn_abi::pipeline::{Blend, BlendTarget, InputElement};
use serde::{Deserialize, Serialize};

pub mod vertex {
    pub const WORLD: u8 = 0;
    pub const PARTICLE_MODEL: u8 = 3;
    pub const FLAT_WORLD: u8 = 4;
    pub const SCREEN: u8 = 7;
    pub const PARTICLE: u8 = 10;
    pub const CONTRAIL: u8 = 11;
    pub const LIGHT_VOLUME: u8 = 12;
    pub const WATER: u8 = 18;
    pub const IMPLICIT: u8 = 20;
    pub const BEAM: u8 = 21;
    pub const COUNT: u8 = 22;
}

/// Entry points: which of a material's shaders a pass asks for.
pub mod entry {
    pub const DEFAULT: u8 = 0;
    pub const ALBEDO: u8 = 1;
    pub const PER_PIXEL: u8 = 3;
    pub const PER_VERTEX: u8 = 4;
    pub const SH: u8 = 5;
    pub const PRT_AMBIENT: u8 = 6;
    pub const PRT_LINEAR: u8 = 7;
    pub const PRT_QUADRATIC: u8 = 8;
    pub const DYNAMIC_LIGHT: u8 = 9;
    pub const SHADOW_GENERATE: u8 = 10;
    pub const ACTIVE_CAMO: u8 = 12;
    pub const LIGHTMAP_DEBUG: u8 = 13;
    pub const PER_VERTEX_COLOR: u8 = 14;
    pub const WATER_TESSELLATION: u8 = 15;
    pub const DYNAMIC_LIGHT_CINEMATIC: u8 = 17;
}

pub mod format {
    pub const FLOAT16_RGBA: u32 = 10;
    pub const R11G11B10: u32 = 11;
    pub const DEPTH32: u32 = 20;
    pub const R10G10B10A2: u32 = 24;
    pub const RGBA8: u32 = 28;
    pub const RGBA8_SRGB: u32 = 29;
    pub const RG16_FLOAT: u32 = 34;
    pub const RG16_UNORM: u32 = 35;
    pub const DEPTH24: u32 = 45;
}

/// `D3D11_PRIMITIVE_TOPOLOGY`.
pub const LIST: u32 = 4;
pub const STRIP: u32 = 5;

/// An index buffer's own type number to a topology (28e7dc).
pub fn topology(index_buffer_type: u8) -> Option<u32> {
    [1, 2, 3, 4, 0, 5]
        .get(usize::from(index_buffer_type))
        .copied()
        .filter(|&t| t != 0)
}

type Element = (&'static str, u32, u32, u32, u32, bool);

const fn v(name: &'static str, index: u32, format: u32, slot: u32, offset: u32) -> Element {
    (name, index, format, slot, offset, false)
}
const fn i(name: &'static str, index: u32, format: u32, slot: u32, offset: u32) -> Element {
    (name, index, format, slot, offset, true)
}

const WORLD: &[Element] = &[
    v("POSITION", 0, 6, 0, 0),
    v("TEXCOORD", 0, 16, 0, 12),
    v("NORMAL", 0, 13, 0, 20),
    v("TANGENT", 0, 13, 0, 28),
    v("BINORMAL", 0, 13, 0, 36),
];
const RIGID: &[Element] = &[
    v("POSITION", 0, 11, 0, 0),
    v("TEXCOORD", 0, 35, 0, 8),
    v("NORMAL", 0, 13, 0, 12),
    v("TANGENT", 0, 13, 0, 20),
    v("BINORMAL", 0, 13, 0, 28),
];
const SKINNED: &[Element] = &[
    v("POSITION", 0, 11, 0, 0),
    v("TEXCOORD", 0, 35, 0, 8),
    v("NORMAL", 0, 13, 0, 12),
    v("TANGENT", 0, 13, 0, 20),
    v("BINORMAL", 0, 13, 0, 28),
    v("BLENDINDICES", 0, 30, 0, 36),
    v("BLENDWEIGHT", 0, 28, 0, 40),
];
const WATER: &[Element] = &[
    i("POSITION", 0, 2, 1, 0),
    i("POSITION", 1, 2, 1, 16),
    i("POSITION", 2, 2, 1, 32),
    i("POSITION", 3, 2, 1, 48),
    i("POSITION", 4, 2, 1, 64),
    i("POSITION", 5, 2, 1, 80),
    i("POSITION", 6, 2, 1, 96),
    i("POSITION", 7, 2, 1, 112),
    i("TEXCOORD", 0, 2, 1, 128),
    i("TEXCOORD", 1, 6, 1, 144),
    i("NORMAL", 0, 2, 3, 0),
    i("NORMAL", 1, 2, 3, 16),
    i("NORMAL", 2, 2, 3, 32),
    i("NORMAL", 3, 2, 3, 48),
    i("NORMAL", 4, 16, 3, 64),
    v("TEXCOORD", 2, 6, 2, 0),
];

/// Per vertex type, the first buffer (2aacf0). Empty: the shader fetches its own vertices.
const BASE: [&[Element]; vertex::COUNT as usize] = [
    WORLD,
    RIGID,
    SKINNED,
    &[], // particle model
    WORLD,
    RIGID,
    SKINNED,
    // Screen.
    &[
        v("POSITION", 0, 16, 0, 0),
        v("TEXCOORD", 0, 16, 0, 8),
        v("COLOR", 0, 87, 0, 16),
    ],
    // Debug.
    &[v("POSITION", 0, 6, 0, 0), v("COLOR", 0, 87, 0, 12)],
    // Transparent.
    &[
        v("POSITION", 0, 6, 0, 0),
        v("TEXCOORD", 0, 16, 0, 12),
        v("COLOR", 0, 87, 0, 20),
    ],
    &[], // particle
    &[], // contrail
    &[], // light volume
    // HUD, simple and fancy.
    &[v("POSITION", 0, 16, 0, 0), v("TEXCOORD", 0, 16, 0, 8)],
    &[
        v("POSITION", 0, 6, 0, 0),
        v("COLOR", 0, 87, 0, 12),
        v("TEXCOORD", 0, 16, 0, 16),
    ],
    // Decorator.
    &[
        v("POSITION", 0, 11, 0, 0),
        v("TEXCOORD", 0, 35, 0, 8),
        v("NORMAL", 0, 13, 0, 12),
        i("TEXCOORD", 1, 12, 1, 0),
        i("TEXCOORD", 2, 28, 1, 8),
        i("TEXCOORD", 3, 28, 1, 12),
    ],
    // Tiny position.
    &[v("POSITION", 0, 13, 0, 0)],
    // Patchy fog.
    &[v("POSITION", 0, 2, 0, 0), v("TEXCOORD", 0, 16, 0, 16)],
    WATER,
    &[], // ripple
    // Implicit.
    &[v("POSITION", 0, 6, 0, 0), v("TEXCOORD", 0, 16, 0, 12)],
    &[], // beam
];

/// The engine stops joining at this many (2aab87). The water mesh has as many of its own, so nothing is added to it.
const MOST_ELEMENTS: usize = 16;

/// The input layout for a vertex type, an entry point and a mesh's light-transfer type (2aadf8, 2aaa38).
/// None: the engine's table has no layout there, so such a draw cannot happen.
pub fn layout(vertex: u8, entry: u8, transfer: u8) -> Option<Vec<InputElement>> {
    use self::entry as e;
    let lighting: &[Element] = match entry {
        e::PER_PIXEL | e::LIGHTMAP_DEBUG => &[v("TEXCOORD", 1, 35, 4, 0)],
        e::PER_VERTEX => &[
            v("TEXCOORD", 3, 28, 4, 0),
            v("TEXCOORD", 4, 28, 4, 4),
            v("TEXCOORD", 5, 28, 4, 8),
            v("TEXCOORD", 6, 28, 4, 12),
            v("TEXCOORD", 7, 28, 4, 16),
        ],
        e::PER_VERTEX_COLOR => &[v("TEXCOORD", 3, 6, 4, 0)],
        _ => &[],
    };
    let uses_transfer = matches!(
        entry,
        e::PRT_AMBIENT | e::PRT_LINEAR | e::PRT_QUADRATIC | e::ACTIVE_CAMO
    );
    let transfer: &[Element] = match transfer {
        1 if uses_transfer => &[v("BLENDWEIGHT", 1, 41, 2, 0)],
        2 if uses_transfer => &[v("BLENDWEIGHT", 1, 28, 2, 0)],
        3 if uses_transfer => &[
            v("BLENDWEIGHT", 1, 13, 2, 0),
            v("BLENDWEIGHT", 2, 13, 2, 8),
            v("BLENDWEIGHT", 3, 13, 2, 16),
        ],
        _ => &[],
    };
    let only_base = matches!(vertex, 3 | 10 | 11 | 12 | 15 | 19 | 21);
    if vertex >= vertex::COUNT
        || only_base && (!lighting.is_empty() || !transfer.is_empty())
        || vertex == vertex::WATER && matches!(entry, e::PER_PIXEL | e::LIGHTMAP_DEBUG)
    {
        return None;
    }
    let element = |&(semantic, index, format, slot, offset, per_instance): &Element| InputElement {
        semantic: semantic.into(),
        index,
        format,
        slot,
        offset,
        per_instance,
        step_rate: u32::from(per_instance),
    };
    Some(
        [BASE[usize::from(vertex)], lighting, transfer]
            .into_iter()
            .flatten()
            .take(MOST_ELEMENTS)
            .map(element)
            .collect(),
    )
}

/// Blend modes 0 to 13 as the engine packs them (277d38): source, destination, operation, the same for alpha, mask.
const BLEND_MODES: [u32; 14] = [
    OFF,
    0x3c88_4442,
    0x3c84_e429,
    0x3c98_a4c5,
    0x3c94_e469,
    0x3c98_44c2,
    0x3e88_5442,
    0x3c98_44c2,
    0x3c88_e447,
    0x3c88_a445,
    0x3c94_c4a6,
    0x3c85_c422,
    0x3c85_c422,
    0x3c98_44c5,
];
/// Exactly this value means blending is off (2792a8).
const OFF: u32 = 0x3c84_4422;
pub const OPAQUE: u8 = 0;
pub const ADD: u8 = 1;
pub const MULTIPLY: u8 = 2;
pub const ALPHA: u8 = 3;
/// What the opaque passes use instead of "off" when the engine's motion blur is on (2d3a252).
pub const MOTION_BLUR: u8 = 11;
pub const HALF_SIZE: u8 = 13;
pub const MODES: std::ops::Range<u8> = 0..14;

/// The blend state for a mode and the write masks of the first four targets. `separate_alpha`: 277eec with 4.
pub fn blend(mode: u8, masks: [u8; 4], separate_alpha: bool) -> Blend {
    let mut key = BLEND_MODES[usize::from(mode)];
    if separate_alpha {
        key = key & !0x03ff_e000 | 0x0099_c000;
    }
    let keys = masks.map(|m| key & 0x03ff_ffff | u32::from(m) << 26);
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

/// Rasterizer and depth-stencil state. Not part of a Metal pipeline, but part of what each rule claims, so the check
/// can compare it with the captures too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Fixed {
    pub bias: Bias,
    pub depth: Depth,
    pub stencil: Option<Stencil>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bias {
    None,
    /// Bias 50331, slope 1.414, clamp the largest float.
    Shadow,
    /// Bias 2, slope 0.5, the same clamp.
    Decal,
}

impl Bias {
    /// Fixed part, slope part, clamp.
    pub fn values(self) -> (i32, f32, f32) {
        match self {
            Self::None => (0, 0.0, 0.0),
            Self::Shadow => (50331, 1.414, f32::MAX),
            Self::Decal => (2, 0.5, f32::MAX),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Depth {
    pub test: bool,
    pub write: bool,
    /// `D3D11_COMPARISON_FUNC`.
    pub compare: u8,
}

/// Same for front and back faces in every mode the engine has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stencil {
    pub read: u8,
    pub write: u8,
    pub fail: u8,
    pub depth_fail: u8,
    pub pass: u8,
    pub compare: u8,
}

/// The engine's depth modes (277f90) that a pass here uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthMode {
    Write,
    Test,
    Off,
    ShadowBias,
    DecalBias,
    Always,
}

impl DepthMode {
    pub fn state(self, depth_format: u32) -> (Bias, Depth) {
        // Halo 3 stores near as 1 in its 32-bit buffer, and near as 0 in the shadow maps.
        let nearer = if depth_format == format::DEPTH32 {
            7
        } else {
            4
        };
        let depth = |test, write, compare| Depth {
            test,
            write,
            compare,
        };
        match self {
            Self::Write => (Bias::None, depth(true, true, nearer)),
            Self::Test => (Bias::None, depth(true, false, nearer)),
            Self::Off => (Bias::None, depth(false, true, 2)),
            Self::ShadowBias => (Bias::Shadow, depth(true, true, nearer)),
            Self::DecalBias => (Bias::Decal, depth(true, false, nearer)),
            Self::Always => (Bias::None, depth(true, true, 8)),
        }
    }
}

/// The engine's stencil modes (278160, and 2782fc for 14 to 16). None: stencil off, or a mode that does not exist.
pub const fn stencil(mode: u8) -> Option<Stencil> {
    const fn s(
        fail: u8,
        depth_fail: u8,
        pass: u8,
        compare: u8,
        read: u8,
        write: u8,
    ) -> Option<Stencil> {
        Some(Stencil {
            read,
            write,
            fail,
            depth_fail,
            pass,
            compare,
        })
    }
    match mode {
        2 => s(2, 3, 2, 8, 0x00, 0x7f),
        3 => s(1, 2, 1, 3, 0xff, 0x7f),
        6 => s(1, 1, 2, 3, 0xff, 0x7f),
        9 => s(1, 1, 3, 8, 0x00, 0x20),
        10 => s(1, 1, 1, 6, 0x20, 0x00),
        14 => Some(packed_stencil(0x4018_9c01_89ff_ffc0)),
        15 => Some(packed_stencil(0x1808_8980_88ff_8040)),
        16 => Some(packed_stencil(0x3818_8b81_888f_f040)),
        _ => None,
    }
}

/// The engine's own packing: bit 6 on, then write mask, read mask, and the front face's four settings.
const fn packed_stencil(bits: u64) -> Stencil {
    Stencil {
        write: (bits >> 7) as u8,
        read: (bits >> 15) as u8,
        fail: (bits >> 23) as u8 & 15,
        depth_fail: (bits >> 27) as u8 & 15,
        pass: (bits >> 31) as u8 & 15,
        compare: (bits >> 39) as u8 & 15,
    }
}

/// Stencil mode 1 with one bit to write: the engine marks one pixel pattern after another (2b717c).
pub const fn stipple_stencil(bit: u8) -> Stencil {
    Stencil {
        write: 1 << bit,
        read: 0,
        fail: 1,
        depth_fail: 1,
        pass: 3,
        compare: 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_modes_unpack() {
        let off = blend(OPAQUE, [15; 4], false);
        assert!(!off.independent && !off.targets[0].enable && off.targets.len() == 1);
        assert_eq!((off.targets[0].src, off.targets[0].dst), (2, 1));
        let alpha = blend(ALPHA, [7, 15, 15, 15], false);
        assert!(alpha.independent && alpha.targets.len() == 8);
        let t = &alpha.targets[0];
        assert_eq!(
            (t.enable, t.src, t.dst, t.op, t.src_alpha, t.dst_alpha),
            (true, 5, 6, 1, 5, 6)
        );
        assert_eq!((t.write_mask, alpha.targets[3].write_mask), (7, 15));
        assert!(!alpha.targets[4].enable && alpha.targets[7].write_mask == 15);
        let decal = blend(MULTIPLY, [15, 15, 0, 15], true);
        assert_eq!(
            (decal.targets[0].src_alpha, decal.targets[0].dst_alpha),
            (14, 6)
        );
    }

    #[test]
    fn a_smaller_mask_turns_off_into_a_blend_that_changes_nothing() {
        let b = blend(OPAQUE, [0, 15, 15, 15], false);
        assert_eq!(
            (b.targets[0].enable, b.targets[0].src, b.targets[0].dst),
            (true, 2, 1)
        );
        assert!(!b.targets[1].enable);
    }

    #[test]
    fn layouts_join_their_parts() {
        let slots = |v, e, t| {
            layout(v, e, t).map(|l| l.iter().map(|x| (x.slot, x.offset)).collect::<Vec<_>>())
        };
        let rigid = [(0, 0), (0, 8), (0, 12), (0, 20), (0, 28)];
        assert_eq!(
            slots(1, entry::ALBEDO, 3),
            Some(rigid.to_vec()),
            "albedo ignores light transfer"
        );
        let mut quadratic = rigid.to_vec();
        quadratic.extend([(2, 0), (2, 8), (2, 16)]);
        assert_eq!(slots(1, entry::PRT_QUADRATIC, 3), Some(quadratic));
        assert_eq!(slots(vertex::PARTICLE, entry::DEFAULT, 0), Some(vec![]));
        assert_eq!(slots(vertex::PARTICLE, entry::PER_VERTEX, 0), None);
        assert_eq!(slots(vertex::COUNT, entry::DEFAULT, 0), None);
        let water = layout(vertex::WATER, entry::PER_VERTEX, 0);
        assert!(water.is_some_and(|w| w[0].step_rate == 1 && w.len() == 16));
    }

    #[test]
    fn packed_stencils_unpack() {
        let expected = Stencil {
            read: 0x1f,
            write: 0xe0,
            fail: 1,
            depth_fail: 1,
            pass: 3,
            compare: 7,
        };
        assert_eq!(stencil(16), Some(expected));
        assert_eq!(stencil(15).map(|s| (s.compare, s.write)), Some((3, 0)));
        assert_eq!(stencil(0), None);
    }

    #[test]
    fn topologies() {
        assert_eq!(
            [3, 4, 5, 9].map(topology),
            [Some(LIST), None, Some(STRIP), None]
        );
    }
}
