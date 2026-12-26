//! The input list: one entry per D3D11 pipeline, in D3D11's own numbers, so a
//! capture can be written down without translating anything. Enum values are the
//! integers in d3d11.h and dxgiformat.h. Shaders are named by the 16-byte DXBC
//! checksum in hex, which is also the file name `<id>.dxbc`.
use crate::{
    Res,
    dxbc::Dxbc,
    resolved::{Color, Element},
};
use objc2_metal::{
    MTLAttributeFormat as A, MTLBlendFactor as F, MTLBlendOperation as O, MTLPixelFormat as P,
    MTLPrimitiveTopologyClass as T,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    /// Where the draw settings came from: "synthetic" or a capture's name.
    pub source: String,
    pub pipelines: Vec<Pipeline>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Pipeline {
    Compute { id: String, cs: String },
    Render(Box<Render>),
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Render {
    pub id: String,
    pub vs: String,
    pub ps: Option<String>,
    /// D3D11_INPUT_ELEMENT_DESC, in order.
    pub input_layout: Vec<InputElement>,
    /// D3D11_PRIMITIVE_TOPOLOGY.
    pub topology: u32,
    /// DXGI_FORMAT of each bound render target *view*; 0 for an empty slot.
    pub rtv_formats: Vec<u32>,
    /// DXGI_FORMAT of the depth view; 0 for none.
    pub dsv_format: u32,
    pub sample_count: u32,
    pub sample_mask: u32,
    pub blend: Blend,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct InputElement {
    pub semantic: String,
    pub index: u32,
    pub format: u32,
    pub slot: u32,
    /// 0xffffffff is D3D11_APPEND_ALIGNED_ELEMENT.
    pub offset: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Blend {
    pub alpha_to_coverage: bool,
    pub independent: bool,
    /// D3D11_RENDER_TARGET_BLEND_DESC, one entry, or one per target if independent.
    pub targets: Vec<BlendTarget>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct BlendTarget {
    pub enable: bool,
    pub src: u32,
    pub dst: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub op_alpha: u32,
    pub write_mask: u32,
}

impl Pipeline {
    pub fn id(&self) -> &str {
        match self {
            Self::Compute { id, .. } => id,
            Self::Render(r) => &r.id,
        }
    }
}

/// DXGI_FORMAT of a render target view -> Metal, as DXMT v0.80 maps it.
pub fn color_format(dxgi: u32) -> Res<P> {
    Ok(match dxgi {
        0 => P::Invalid,
        2 => P::RGBA32Float,
        3 => P::RGBA32Uint,
        4 => P::RGBA32Sint,
        10 => P::RGBA16Float,
        11 => P::RGBA16Unorm,
        12 => P::RGBA16Uint,
        13 => P::RGBA16Snorm,
        14 => P::RGBA16Sint,
        16 => P::RG32Float,
        17 => P::RG32Uint,
        18 => P::RG32Sint,
        24 => P::RGB10A2Unorm,
        25 => P::RGB10A2Uint,
        26 => P::RG11B10Float,
        28 => P::RGBA8Unorm,
        29 => P::RGBA8Unorm_sRGB,
        30 => P::RGBA8Uint,
        31 => P::RGBA8Snorm,
        32 => P::RGBA8Sint,
        34 => P::RG16Float,
        35 => P::RG16Unorm,
        36 => P::RG16Uint,
        37 => P::RG16Snorm,
        38 => P::RG16Sint,
        41 => P::R32Float,
        42 => P::R32Uint,
        43 => P::R32Sint,
        49 => P::RG8Unorm,
        50 => P::RG8Uint,
        51 => P::RG8Snorm,
        52 => P::RG8Sint,
        54 => P::R16Float,
        56 => P::R16Unorm,
        57 => P::R16Uint,
        58 => P::R16Snorm,
        59 => P::R16Sint,
        61 => P::R8Unorm,
        62 => P::R8Uint,
        63 => P::R8Snorm,
        64 => P::R8Sint,
        65 => P::A8Unorm,
        85 => P::B5G6R5Unorm,
        86 => P::BGR5A1Unorm,
        87 => P::BGRA8Unorm,
        91 => P::BGRA8Unorm_sRGB,
        n => return Err(format!("DXGI_FORMAT {n} has no render-target mapping")),
    })
}

/// DXGI_FORMAT of a depth view -> Metal. D24S8 does not exist on Apple chips.
pub fn depth_format(dxgi: u32) -> Res<(P, P)> {
    Ok(match dxgi {
        0 => (P::Invalid, P::Invalid),
        20 | 45 => (P::Depth32Float_Stencil8, P::Depth32Float_Stencil8),
        40 => (P::Depth32Float, P::Invalid),
        55 => (P::Depth16Unorm, P::Invalid),
        n => return Err(format!("DXGI_FORMAT {n} has no depth mapping")),
    })
}

/// True for D24_UNORM_S8_UINT: the game asks for 24-bit whole-number depth and
/// gets 32-bit float, so depth values and depth bias are not bit for bit equal.
pub fn depth_is_widened(dxgi: u32) -> bool {
    dxgi == 45
}

/// Constant depth bias -> (what Metal's setDepthBias gets, how far to shift the
/// viewport's depth range). D3D11 counts the bias in steps of the depth format.
/// For D24 a step is always 1/2^24, but we store D24 as a float, and there Metal
/// (like D3D11 for float depth) makes the step smaller for smaller depths. So the
/// constant part becomes a plain shift, the same at every depth, and only the
/// slope part is left to Metal. A bias clamp limits the sum of both parts, which
/// this cannot do.
pub fn depth_bias(dsv: u32, bias: i32, clamp: f32) -> Res<(f32, f64)> {
    if !depth_is_widened(dsv) || bias == 0 {
        return Ok((bias as f32, 0.0));
    }
    if clamp != 0.0 && clamp.abs() < 1.0 {
        return Err(format!("depth bias clamp {clamp} on 24-bit depth"));
    }
    Ok((0.0, f64::from(bias) / 16_777_216.0))
}

/// DXGI_FORMAT of a vertex element -> (Metal, bytes).
fn attribute_format(dxgi: u32) -> Res<(A, u32)> {
    Ok(match dxgi {
        2 => (A::Float4, 16),
        3 => (A::UInt4, 16),
        4 => (A::Int4, 16),
        6 => (A::Float3, 12),
        7 => (A::UInt3, 12),
        8 => (A::Int3, 12),
        10 => (A::Half4, 8),
        11 => (A::UShort4Normalized, 8),
        12 => (A::UShort4, 8),
        13 => (A::Short4Normalized, 8),
        14 => (A::Short4, 8),
        16 => (A::Float2, 8),
        17 => (A::UInt2, 8),
        18 => (A::Int2, 8),
        24 => (A::UInt1010102Normalized, 4),
        26 => (A::FloatRG11B10, 4),
        28 => (A::UChar4Normalized, 4),
        30 => (A::UChar4, 4),
        31 => (A::Char4Normalized, 4),
        32 => (A::Char4, 4),
        34 => (A::Half2, 4),
        35 => (A::UShort2Normalized, 4),
        36 => (A::UShort2, 4),
        37 => (A::Short2Normalized, 4),
        38 => (A::Short2, 4),
        41 => (A::Float, 4),
        42 => (A::UInt, 4),
        43 => (A::Int, 4),
        49 => (A::UChar2Normalized, 2),
        50 => (A::UChar2, 2),
        51 => (A::Char2Normalized, 2),
        52 => (A::Char2, 2),
        54 => (A::Half, 2),
        56 => (A::UShortNormalized, 2),
        57 => (A::UShort, 2),
        58 => (A::ShortNormalized, 2),
        59 => (A::Short, 2),
        61 => (A::UCharNormalized, 1),
        62 => (A::UChar, 1),
        63 => (A::CharNormalized, 1),
        64 => (A::Char, 1),
        87 => (A::UChar4Normalized_BGRA, 4),
        n => return Err(format!("DXGI_FORMAT {n} has no vertex mapping")),
    })
}

/// D3D11_PRIMITIVE_TOPOLOGY -> topology class.
pub fn topology(d3d: u32) -> Res<T> {
    Ok(match d3d {
        1 => T::Point,
        2 | 3 => T::Line,
        4 | 5 => T::Triangle,
        n => return Err(format!("D3D11_PRIMITIVE_TOPOLOGY {n} is not supported")),
    })
}

fn blend_factor(d3d: u32, alpha: bool) -> Res<F> {
    if alpha && matches!(d3d, 3 | 4 | 9 | 10 | 16 | 17) {
        return Err(format!(
            "D3D11_BLEND {d3d} is a colour factor, which D3D11 forbids for alpha"
        ));
    }
    Ok(match d3d {
        1 => F::Zero,
        2 => F::One,
        3 => F::SourceColor,
        4 => F::OneMinusSourceColor,
        5 => F::SourceAlpha,
        6 => F::OneMinusSourceAlpha,
        7 => F::DestinationAlpha,
        8 => F::OneMinusDestinationAlpha,
        9 => F::DestinationColor,
        10 => F::OneMinusDestinationColor,
        11 => F::SourceAlphaSaturated,
        14 if alpha => F::BlendAlpha,
        15 if alpha => F::OneMinusBlendAlpha,
        14 => F::BlendColor,
        15 => F::OneMinusBlendColor,
        16 => F::Source1Color,
        17 => F::OneMinusSource1Color,
        18 => F::Source1Alpha,
        19 => F::OneMinusSource1Alpha,
        n => return Err(format!("D3D11_BLEND {n} does not exist")),
    })
}

fn blend_op(d3d: u32) -> Res<O> {
    Ok(match d3d {
        1 => O::Add,
        2 => O::Subtract,
        3 => O::ReverseSubtract,
        4 => O::Min,
        5 => O::Max,
        n => return Err(format!("D3D11_BLEND_OP {n} does not exist")),
    })
}

impl BlendTarget {
    /// Everything but the format. Values D3D11 would refuse are refused here.
    fn color(&self) -> Res<Color> {
        if self.write_mask > 15 {
            return Err(format!(
                "write mask {:#x} has bits above 0xf",
                self.write_mask
            ));
        }
        let mut c = Color {
            // D3D: R=1 G=2 B=4 A=8. Metal: R=8 G=4 B=2 A=1.
            write_mask: u64::from((self.write_mask as u8).reverse_bits() >> 4),
            ..Color::default()
        };
        if self.enable {
            c.blend = true;
            c.src = blend_factor(self.src, false)?.0 as u64;
            c.dst = blend_factor(self.dst, false)?.0 as u64;
            c.op = blend_op(self.op)?.0 as u64;
            c.src_alpha = blend_factor(self.src_alpha, true)?.0 as u64;
            c.dst_alpha = blend_factor(self.dst_alpha, true)?.0 as u64;
            c.op_alpha = blend_op(self.op_alpha)?.0 as u64;
        }
        Ok(c)
    }
}

impl Render {
    /// Stop on settings that D3D11 itself refuses, or that would otherwise be
    /// dropped without a word. The shaders are not needed for any of it.
    pub fn check(&self) -> Res<()> {
        let stop = |why: String| Err(format!("{}: {why}", self.id));
        if self.ps.is_none() && self.sample_mask != u32::MAX {
            return stop(format!(
                "sample mask {:#x} without a pixel shader: the mask is built into the pixel shader, so it would be lost",
                self.sample_mask
            ));
        }
        // D3D11 reads only the first entry unless blending is independent.
        let read = if self.blend.independent { 8 } else { 1 };
        for (rt, t) in self.blend.targets.iter().take(read).enumerate() {
            if let Err(e) = t.color() {
                return stop(format!("blend entry {rt}: {e}"));
            }
        }
        for (i, e) in self.input_layout.iter().enumerate() {
            let name = format!("input element {i} ({}{})", e.semantic, e.index);
            // D3D11.3 functional spec 4.4.6: aligned to its size, at most 4.
            let align = attribute_format(e.format)?.1.min(4);
            if e.offset != u32::MAX && !e.offset.is_multiple_of(align) {
                return stop(format!(
                    "{name}: offset {} is not a multiple of {align}",
                    e.offset
                ));
            }
            if !e.per_instance && e.step_rate != 0 {
                return stop(format!(
                    "{name}: step rate {} on per-vertex data",
                    e.step_rate
                ));
            }
            for (j, o) in self.input_layout[..i].iter().enumerate() {
                if o.index == e.index && o.semantic.eq_ignore_ascii_case(&e.semantic) {
                    return stop(format!("{name}: the same input as element {j}"));
                }
                if o.slot == e.slot
                    && (o.per_instance, o.step_rate) != (e.per_instance, e.step_rate)
                {
                    return stop(format!(
                        "{name}: slot {} steps differently in element {j}",
                        e.slot
                    ));
                }
            }
        }
        Ok(())
    }

    fn blend_for(&self, rt: usize) -> Res<&BlendTarget> {
        let i = if self.blend.independent { rt } else { 0 };
        let missing = || format!("{}: no blend entry for target {rt}", self.id);
        self.blend.targets.get(i).ok_or_else(missing)
    }

    pub fn dual_source(&self) -> bool {
        self.blend.targets.first().is_some_and(|t| {
            let f = [t.src, t.dst, t.src_alpha, t.dst_alpha];
            t.enable && f.iter().any(|v| (16..=19).contains(v))
        })
    }

    /// Bit per target whose format stores 8-bit unorm; the converted pixel
    /// shader rounds its output for those (DXMT's IsUnorm8RenderTargetFormat).
    pub fn unorm8_mask(&self) -> u32 {
        let hit = |f: &u32| matches!(f, 28 | 49 | 61 | 65 | 87);
        let bits = self.rtv_formats.iter().enumerate();
        bits.filter(|(_, f)| hit(f)).map(|(i, _)| 1 << i).sum()
    }

    /// Colour targets for Metal. `written` is the mask of targets the pixel
    /// shader writes: D3D11 leaves the others untouched, so they get no blend.
    pub fn colors(&self, written: u32) -> Res<Vec<Color>> {
        if self.rtv_formats.len() > 8 {
            return Err(format!("{}: more than 8 targets", self.id));
        }
        self.rtv_formats
            .iter()
            .enumerate()
            .map(|(rt, f)| {
                let format = color_format(*f)?;
                if format == P::Invalid || written & (1 << rt) == 0 {
                    return Ok(Color {
                        format: format.0 as u64,
                        ..Color::default()
                    });
                }
                let blend = self.blend_for(rt)?.color();
                let mut c = blend.map_err(|e| format!("{}: target {rt}: {e}", self.id))?;
                c.format = format.0 as u64;
                Ok(c)
            })
            .collect()
    }

    /// The input layout as the converted vertex shader wants it: by register,
    /// with every offset worked out. Same rules as DXMT and CreateInputLayout.
    pub fn elements(&self, vs: &Dxbc) -> Res<Vec<Element>> {
        let mut next = [0u32; 32];
        let mut out: Vec<Element> = vec![];
        for e in &self.input_layout {
            let (format, bytes) = attribute_format(e.format)?;
            let end = next
                .get_mut(e.slot as usize)
                .ok_or_else(|| format!("{}: vertex slot {}", self.id, e.slot))?;
            let offset = match e.offset {
                u32::MAX => end.next_multiple_of(bytes.min(4)),
                n => n,
            };
            *end = offset + bytes;
            let input = vs
                .inputs
                .iter()
                .find(|p| p.index == e.index && p.semantic.eq_ignore_ascii_case(&e.semantic));
            if let Some(p) = input {
                out.push(Element {
                    register: p.register,
                    slot: e.slot,
                    offset,
                    format: format.0 as u32,
                    per_instance: e.per_instance,
                    step_rate: if e.per_instance { e.step_rate } else { 1 },
                });
            }
        }
        for p in vs.inputs.iter().filter(|p| p.system_value == 0) {
            if !out.iter().any(|e| e.register == p.register) {
                return Err(format!(
                    "{}: vertex shader {} needs {}{}, which the input layout does not give",
                    self.id, vs.id, p.semantic, p.index
                ));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(semantic: &str, format: u32, offset: u32) -> InputElement {
        InputElement {
            semantic: semantic.into(),
            index: 0,
            format,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        }
    }

    fn good() -> Render {
        Render {
            id: "t".into(),
            vs: String::new(),
            ps: Some(String::new()),
            input_layout: vec![element("POSITION", 6, 0), element("TEXCOORD", 34, 12)],
            topology: 4,
            rtv_formats: vec![28, 0, 10],
            dsv_format: 45,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![BlendTarget {
                    enable: true,
                    src: 5,
                    dst: 6,
                    op: 1,
                    src_alpha: 14,
                    dst_alpha: 1,
                    op_alpha: 1,
                    write_mask: 1,
                }],
            },
        }
    }

    /// Spoil one thing in a good pipeline: `check` has to refuse it and say why.
    fn refused(says: &str, spoil: impl Fn(&mut Render)) {
        good().check().expect("the unspoiled pipeline is fine");
        let mut r = good();
        spoil(&mut r);
        let why = r.check().expect_err(says);
        assert!(why.contains(says), "wanted \"{says}\", got \"{why}\"");
    }

    fn accepted(change: impl Fn(&mut Render)) {
        let mut r = good();
        change(&mut r);
        r.check().expect("legal in D3D11");
    }

    #[test]
    fn write_mask_is_mirrored() {
        let c = good().colors(0b001).expect("colours");
        assert_eq!(c[0].write_mask, 8); // red only
        assert_eq!(c[0].src_alpha, F::BlendAlpha.0 as u64);
        assert_eq!(c[1].format, 0);
        assert!(!c[2].blend && c[2].write_mask == 0); // the shader does not write it
        assert_eq!(good().unorm8_mask(), 1);
    }

    #[test]
    fn write_masks_above_15_are_refused() {
        for mask in 0..=15 {
            accepted(|r| r.blend.targets[0].write_mask = mask);
        }
        for mask in [16, 0x1f0, 0xff, u32::MAX] {
            refused("bits above", |r| r.blend.targets[0].write_mask = mask);
            // also where the check was not called
            let mut r = good();
            r.blend.targets[0].write_mask = mask;
            assert!(r.colors(1).is_err());
        }
        // also in an entry whose target the shader never writes
        refused("blend entry 1", |r| {
            r.blend.independent = true;
            let mut second = r.blend.targets[0].clone();
            second.write_mask = 16;
            r.blend.targets.push(second);
        });
    }

    #[test]
    fn sample_mask_needs_a_pixel_shader() {
        for mask in [0, 1, 0xffff] {
            refused("without a pixel shader", |r| {
                r.ps = None;
                r.sample_mask = mask;
            });
            accepted(|r| r.sample_mask = mask);
        }
        accepted(|r| r.ps = None);
    }

    #[test]
    fn colour_factors_are_refused_for_alpha() {
        for f in [3, 4, 9, 10, 16, 17] {
            refused("forbids for alpha", |r| r.blend.targets[0].src_alpha = f);
            refused("forbids for alpha", |r| r.blend.targets[0].dst_alpha = f);
            accepted(|r| r.blend.targets[0].src = f);
        }
        for f in [1, 2, 5, 6, 7, 8, 11, 14, 15, 18, 19] {
            accepted(|r| r.blend.targets[0].src_alpha = f);
        }
    }

    #[test]
    fn unknown_blend_values_are_refused() {
        for f in [0, 12, 13, 20] {
            refused("does not exist", |r| r.blend.targets[0].src = f);
            refused("does not exist", |r| r.blend.targets[0].dst_alpha = f);
        }
        for op in [0, 6] {
            refused("does not exist", |r| r.blend.targets[0].op = op);
            refused("does not exist", |r| r.blend.targets[0].op_alpha = op);
        }
    }

    #[test]
    fn misaligned_offsets_are_refused() {
        refused("not a multiple of 4", |r| r.input_layout[1].offset = 14);
        refused("not a multiple of 2", |r| {
            r.input_layout[1] = element("TEXCOORD", 54, 13); // R16_FLOAT
        });
        accepted(|r| r.input_layout[1] = element("TEXCOORD", 54, 14));
        accepted(|r| r.input_layout[1] = element("TEXCOORD", 61, 13)); // R8_UNORM
        accepted(|r| r.input_layout[1].offset = u32::MAX);
    }

    #[test]
    fn duplicate_elements_are_refused() {
        refused("the same input as element 0", |r| {
            r.input_layout.push(element("position", 6, 16));
        });
        accepted(|r| {
            r.input_layout.push(element("POSITION", 6, 16));
            r.input_layout[2].index = 1;
        });
    }

    #[test]
    fn step_rates_follow_d3d11() {
        refused("on per-vertex data", |r| r.input_layout[1].step_rate = 1);
        for rate in [0, 1, 3] {
            accepted(|r| {
                r.input_layout[1].slot = 1;
                r.input_layout[1].per_instance = true;
                r.input_layout[1].step_rate = rate;
            });
        }
        refused("steps differently", |r| {
            r.input_layout[1].per_instance = true
        });
    }

    #[test]
    fn unknown_formats_are_refused() {
        assert!(color_format(88).is_err());
        assert!(depth_format(46).is_err());
        assert!(topology(0).is_err() && topology(35).is_err());
        let mut r = good();
        r.input_layout[0].format = 88;
        assert!(r.check().is_err());
    }

    #[test]
    fn depth_bias_on_24_bits_is_the_same_at_every_depth() {
        let shadow = depth_bias(45, 50331, f32::MAX).expect("Halo 3's shadow maps");
        assert_eq!(shadow, (0.0, 50331.0 / 16_777_216.0));
        assert_eq!(depth_bias(20, 2, 0.0), Ok((2.0, 0.0))); // real float depth: Metal's own
        assert_eq!(depth_bias(45, 0, 0.001), Ok((0.0, 0.0)));
        assert!(depth_bias(45, 5, 0.001).is_err());
    }

    #[test]
    fn depth_24_becomes_32_bit_float() {
        let d32 = P::Depth32Float_Stencil8;
        assert_eq!(depth_format(45).expect("D24S8"), (d32, d32));
        assert!(depth_is_widened(45) && !depth_is_widened(20));
    }
}
