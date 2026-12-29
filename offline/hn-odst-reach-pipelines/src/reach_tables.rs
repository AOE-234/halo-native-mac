//! What Reach's engine keeps in tables of its own: vertex layouts, blend modes, target formats. Read from
//! `haloreach.dll`; the offset of the function or table is given with each.
use hn_abi::pipeline::{Blend, BlendTarget, InputElement};

pub mod vertex {
    pub const WORLD: u8 = 0;
    pub const RIGID: u8 = 1;
    pub const PARTICLE_MODEL: u8 = 3;
    pub const FLAT_WORLD: u8 = 4;
    pub const SCREEN: u8 = 7;
    pub const PARTICLE: u8 = 10;
    pub const CONTRAIL: u8 = 11;
    pub const LIGHT_VOLUME: u8 = 12;
    pub const PLANE: u8 = 17;
    pub const WATER: u8 = 18;
    pub const BEAM: u8 = 21;
    pub const LIGHT_VOLUME_INSTANCE: u8 = 30;
    pub const MOVIE: u8 = 31;
    pub const COUNT: u8 = 32;
}

/// `DXGI_FORMAT`s of the engine's surfaces (their table is at bb9230).
pub mod format {
    pub const FLOAT32_RGBA: u32 = 2;
    pub const FLOAT16_RGBA: u32 = 10;
    pub const DEPTH32: u32 = 20;
    pub const R10G10B10A2: u32 = 24;
    /// The lit scene.
    pub const R11G11B10: u32 = 26;
    /// The screen too: its view is made without a format of its own (267006), and our back buffer is this.
    pub const RGBA8: u32 = 28;
    pub const RGBA8_SRGB: u32 = 29;
    pub const RG16_FLOAT: u32 = 34;
    pub const RG16: u32 = 35;
    /// The depth of the half-size particles, among others. The engine asks for 40, a plain 32-bit float. The app makes it with a stencil, like all depth it draws into
    /// (`boot_odst_reach.rs`), so that is what the pipelines are asked for with.
    pub const DEPTH32_FLOAT: u32 = 20;
    pub const R32_FLOAT: u32 = 41;
    pub const DEPTH24: u32 = 45;
    pub const RG8: u32 = 49;
    pub const BGRX8_SRGB: u32 = 93;
    /// Of a mesh's light transfer of the third kind.
    pub const R10G10B10A2_UINT: u32 = 25;
}

/// `D3D11_PRIMITIVE_TOPOLOGY`.
pub const LIST: u32 = 4;
pub const STRIP: u32 = 5;

/// An index buffer's own type number to a topology.
pub fn topology(index_buffer_type: u8) -> Option<u32> {
    match index_buffer_type {
        3 => Some(LIST),
        5 => Some(STRIP),
        _ => None,
    }
}

type Element = (&'static str, u32, u32, u32, u32, bool);

const fn v(name: &'static str, index: u32, format: u32, slot: u32, offset: u32) -> Element {
    (name, index, format, slot, offset, false)
}
const fn i(name: &'static str, index: u32, format: u32, slot: u32, offset: u32) -> Element {
    (name, index, format, slot, offset, true)
}

const WORLD: &[Element] = &[
    v("POSITION", 0, 2, 0, 0),
    v("TEXCOORD", 0, 34, 0, 16),
    v("NORMAL", 0, 13, 0, 20),
    v("TANGENT", 0, 13, 0, 28),
];
const RIGID: &[Element] = &[
    v("POSITION", 0, 2, 0, 0),
    v("TEXCOORD", 0, 35, 0, 16),
    v("NORMAL", 0, 13, 0, 20),
    v("TANGENT", 0, 13, 0, 28),
];
/// The table has it so: `TEXCOORD` starts in the fourth number of `POSITION`. Direct3D allows that, and what the engine
/// asks for is what has to be found, so it stays. No pipeline of the 42 maps uses it.
const TESSELLATED: &[Element] = &[
    v("POSITION", 0, 2, 0, 0),
    v("TEXCOORD", 0, 16, 0, 12),
    v("NORMAL", 0, 6, 0, 20),
    v("TANGENT", 0, 2, 0, 32),
];

/// Per vertex type, the first buffer (29433c fills the table at d1adf0). Empty: the shader fetches its own vertices.
const BASE: [&[Element]; vertex::COUNT as usize] = [
    WORLD,
    RIGID,
    // Skinned.
    &[
        RIGID[0],
        RIGID[1],
        RIGID[2],
        RIGID[3],
        v("BLENDINDICES", 0, 30, 0, 36),
        v("BLENDWEIGHT", 0, 28, 0, 40),
    ],
    &[], // particle model
    WORLD,
    RIGID,
    &[
        RIGID[0],
        RIGID[1],
        RIGID[2],
        RIGID[3],
        // 46 is what the table has. Direct3D refuses a layout with it, and no map has such a mesh.
        v("BLENDINDICES", 0, 30, 0, 46),
        v("BLENDWEIGHT", 0, 28, 0, 40),
    ],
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
        v("POSITION", 0, 6, 0, 0),
        v("TEXCOORD", 0, 16, 0, 12),
        v("NORMAL", 0, 6, 0, 20),
        i("POSITION", 1, 42, 1, 0),
        i("COLOR", 2, 30, 1, 4),
        i("NORMAL", 1, 31, 1, 8),
        i("COLOR", 1, 28, 1, 12),
    ],
    // Tiny position.
    &[v("POSITION", 0, 13, 0, 0)],
    &[v("POSITION", 0, 2, 0, 0)],
    // Water.
    &[
        i("POSITION", 0, 2, 1, 0),
        i("POSITION", 1, 2, 1, 16),
        i("POSITION", 2, 2, 1, 32),
        i("POSITION", 3, 2, 1, 48),
        i("POSITION", 4, 2, 1, 64),
        i("POSITION", 5, 2, 1, 80),
        i("POSITION", 6, 2, 1, 96),
        i("POSITION", 7, 2, 1, 112),
        i("TEXCOORD", 0, 2, 1, 128),
        i("TEXCOORD", 1, 2, 1, 144),
        i("TEXCOORD", 2, 16, 1, 160),
        i("NORMAL", 0, 2, 3, 0),
        i("NORMAL", 1, 16, 3, 16),
        v("TEXCOORD", 3, 6, 2, 0),
    ],
    &[], // ripple
    // Implicit.
    &[v("POSITION", 0, 6, 0, 0), v("TEXCOORD", 0, 16, 0, 12)],
    &[], // beam
    TESSELLATED,
    TESSELLATED,
    &[
        v("POSITION", 0, 2, 0, 0),
        v("TEXCOORD", 0, 16, 0, 16),
        v("NORMAL", 0, 6, 0, 24),
        v("TANGENT", 0, 2, 0, 36),
        v("BLENDINDICES", 0, 30, 0, 52),
        v("BLENDWEIGHT", 0, 28, 0, 56),
    ],
    &[],
    // Imposters of the level's pieces, then of objects.
    &[v("POSITION", 0, 6, 0, 0), v("COLOR", 0, 28, 0, 12)],
    &[
        IMPOSTER[0],
        IMPOSTER[1],
        IMPOSTER[2],
        IMPOSTER[3],
        IMPOSTER[4],
        IMPOSTER[5],
        IMPOSTER[6],
    ],
    RIGID,
    &[
        v("POSITION", 0, 6, 0, 0),
        v("TEXCOORD", 0, 35, 0, 12),
        v("NORMAL", 0, 13, 0, 16),
        v("TANGENT", 0, 13, 0, 24),
        v("BLENDINDICES", 0, 30, 0, 32),
        v("BLENDWEIGHT", 0, 28, 0, 36),
    ],
    &[i("COLOR", 0, 10, 0, 0)],
    &[v("POSITION", 0, 16, 0, 0), v("TEXCOORD", 0, 2, 0, 8)],
];

/// Many imposters in one draw (a33740).
const IMPOSTER: &[Element] = &[
    v("POSITION", 0, 28, 0, 0),
    v("NORMAL", 0, 10, 0, 4),
    v("TEXCOORD", 1, 28, 2, 0),
    v("TEXCOORD", 2, 28, 2, 4),
    v("TEXCOORD", 3, 28, 2, 8),
    v("TEXCOORD", 4, 28, 2, 12),
    v("TEXCOORD", 5, 28, 2, 16),
    v("TEXCOORD", 6, 28, 2, 20),
    i("TANGENT", 0, 10, 4, 0),
    i("BINORMAL", 0, 2, 4, 8),
    i("COLOR", 0, 10, 4, 24),
    i("COLOR", 1, 10, 4, 32),
];
/// The planes of the fog that lies flat (a33730).
const PLANE: &[Element] = &[v("POSITION", 0, 6, 0, 0)];

fn elements(lists: &[&[Element]]) -> Vec<InputElement> {
    let element = |&(semantic, index, format, slot, offset, per_instance): &Element| InputElement {
        semantic: semantic.into(),
        index,
        format,
        slot,
        offset,
        per_instance,
        step_rate: u32::from(per_instance),
    };
    lists.iter().copied().flatten().map(element).collect()
}

/// The input layout for a vertex type, an entry point and a mesh's light-transfer type. None: the engine has none.
pub fn layout(vertex: u8, entry: u8, transfer: u8) -> Option<Vec<InputElement>> {
    let base = BASE.get(usize::from(vertex))?;
    if vertex == vertex::WATER {
        return Some(elements(&[base]));
    }
    let lighting: &[Element] = match entry {
        3 | 13 | 18 => &[v("TEXCOORD", 1, 35, 4, 0)],
        4 | 19 => &[v("TEXCOORD", 3, 30, 4, 0)],
        14 => &[v("TEXCOORD", 3, 6, 4, 0)],
        _ => &[],
    };
    let uses_transfer = matches!(entry, 6 | 7 | 8 | 12 | 21 | 23);
    let transfer: &[Element] = match transfer {
        1 if uses_transfer => &[v("BLENDWEIGHT", 1, 41, 2, 0)],
        2 if uses_transfer => &[v("BLENDWEIGHT", 1, 28, 2, 0)],
        3 if uses_transfer => &[
            v("BLENDWEIGHT", 1, format::R10G10B10A2_UINT, 2, 0),
            v("BLENDWEIGHT", 2, format::R10G10B10A2_UINT, 2, 4),
            v("BLENDWEIGHT", 3, format::R10G10B10A2_UINT, 2, 8),
        ],
        _ => &[],
    };
    Some(elements(&[base, lighting, transfer]))
}

/// The engine's own shaders, whose draws set a layout of their own in two places (25f1ac, 29eea8).
pub fn engine_layout(shader: usize, entry: u8, vertex: u8) -> Option<Vec<InputElement>> {
    match (shader, entry) {
        (0x74, 12) => Some(elements(&[IMPOSTER])),
        (0x8e, _) => Some(elements(&[PLANE])),
        _ => layout(vertex, 0, 0),
    }
}

/// Blend modes as the engine packs them (2524bc): source, destination, operation, the same for alpha, write mask.
/// Mode 4 is not one value: see `blend`.
const BLEND_MODES: [u32; 18] = [
    OFF,
    0x3c88_4442,
    0x3c84_e429,
    0x3c98_a4c5,
    0x3c98_a4c5,
    0x3c98_44c2,
    0x3e88_5442,
    0x3c98_44c2,
    0x3c88_e447,
    0x3c88_a445,
    0x3c94_c4a6,
    0x3c85_c422,
    0x3c85_c422,
    0x3e08_44a6,
    0x3cbd_c5ee,
    0x3c94_44a2,
    0x3c88_e449,
    0x3e08_5042,
];
/// Exactly this value means blending is off (297470).
const OFF: u32 = 0x3c84_4422;
/// Alpha factors that replace a mode's own (252794). 0: the mode's own.
const SEPARATE_ALPHA: [u32; 6] = [0, 0x84_4000, 0x88_4000, 0x84_e000, 0x98_2000, 0x99_c000];
const ALPHA_BITS: u32 = 0x03ff_e000;

pub mod mode {
    pub const OPAQUE: u8 = 0;
    pub const ADD: u8 = 1;
    pub const ALPHA: u8 = 3;
    pub const PREMULTIPLIED: u8 = 5;
    pub const COUNT: u8 = 18;
    pub const ALL: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17];
}

/// The key of the second target while a decal that is drawn in two steps is drawn (22cf30).
pub const TWO_STEP_DECAL: u32 = 0x3c88_24c5;

/// The four packed values the engine holds for a mode and a separate alpha setting, before the write masks.
pub fn keys(mode: u8, separate_alpha: u8) -> [u32; 4] {
    let key = BLEND_MODES[usize::from(mode)];
    if mode == 4 {
        let alpha = |key| key & !ALPHA_BITS | SEPARATE_ALPHA[5];
        return [0x3c99_c469, 0x3c98_a4c5, alpha(key), alpha(key)];
    }
    [match separate_alpha {
        0 => key,
        n => key & !ALPHA_BITS | SEPARATE_ALPHA[usize::from(n)],
    }; 4]
}

pub fn blend(keys: [u32; 4], masks: [u8; 4]) -> Blend {
    let mut masked = keys;
    for (key, mask) in masked.iter_mut().zip(masks) {
        *key = *key & 0x03ff_ffff | u32::from(mask) << 26;
    }
    let independent = masked.iter().any(|&k| k != masked[0]);
    let targets = if independent {
        // Direct3D has eight; the engine leaves the last four at "off".
        masked.into_iter().chain([OFF; 4]).map(unpack).collect()
    } else {
        vec![unpack(masked[0])]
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

    #[test]
    fn off_is_off_only_with_every_write() {
        assert!(!blend(keys(0, 0), [15; 4]).targets[0].enable);
        // The engine compares the whole value, mask included.
        assert!(blend(keys(0, 0), [7; 4]).targets[0].enable);
        // Setting 1 spells the same alpha as "off".
        assert!(!blend(keys(0, 1), [15; 4]).targets[0].enable);
        assert!(blend(keys(0, 5), [15; 4]).targets[0].enable);
    }

    #[test]
    fn separate_alpha_leaves_colour_alone() {
        for mode in (0..mode::COUNT).filter(|&m| m != 4) {
            let (own, other) = (
                blend(keys(mode, 0), [7; 4]).targets,
                blend(keys(mode, 5), [7; 4]).targets,
            );
            let colour = |t: &BlendTarget| (t.src, t.dst, t.op);
            assert_eq!(colour(&own[0]), colour(&other[0]), "mode {mode}");
            assert_eq!((other[0].src_alpha, other[0].dst_alpha), (14, 6));
        }
        assert_eq!(blend(keys(4, 0), [15; 4]).targets.len(), 8);
    }

    #[test]
    fn a_layout_has_the_part_its_entry_needs() {
        let slots =
            |v, e, t| -> Vec<u32> { layout(v, e, t).unwrap().iter().map(|x| x.slot).collect() };
        assert_eq!(slots(1, 1, 3), [0, 0, 0, 0]);
        assert_eq!(slots(1, 3, 3), [0, 0, 0, 0, 4]);
        assert_eq!(slots(1, 6, 3), [0, 0, 0, 0, 2, 2, 2]);
        assert_eq!(layout(vertex::WATER, 18, 0).unwrap().len(), 14);
        assert!(layout(vertex::COUNT, 0, 0).is_none());
    }

    /// The layouts are the engine's own (the table at a334e0 is read only), with its two oddities. A slip of ours would
    /// show up here as a third.
    #[test]
    fn every_layout_is_one_that_direct3d_takes_but_for_the_engines_own_slip() {
        use hn_abi::pipeline::{DepthOutput, RenderDesc, ShaderId};
        let (mut refused, mut overlapping) = (vec![], vec![]);
        for vertex in 0..vertex::COUNT {
            let elements = layout(vertex, 0, 0).unwrap();
            let end = |e: &InputElement| {
                e.offset + hn_shaders::formats::attribute_format(e.format).unwrap().1
            };
            let overlaps = |i: usize| {
                let e = &elements[i];
                elements[..i]
                    .iter()
                    .any(|o| o.slot == e.slot && o.offset < end(e) && e.offset < end(o))
            };
            if (0..elements.len()).any(overlaps) {
                overlapping.push(vertex);
            }
            let r = RenderDesc {
                vs: ShaderId([1; 16]),
                hs: None,
                ds: None,
                ps: None,
                input_layout: elements,
                topology: LIST,
                rtv_formats: vec![],
                dsv_format: format::DEPTH32,
                sample_count: 1,
                sample_mask: u32::MAX,
                blend: blend(keys(0, 0), [15; 4]),
                depth_output: DepthOutput::Metal,
            };
            if let Err(why) = hn_shaders::state::check(&r) {
                assert!(why.contains("offset 46 is not a multiple of 4"), "{why}");
                refused.push(vertex);
            }
        }
        assert_eq!((refused, overlapping), (vec![6], vec![22, 23]));
    }
}
