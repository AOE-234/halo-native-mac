//! One Direct3D pipeline description, checked, spelled in one way, and turned into what a converted shader and Metal
//! need. Moved from Step 0 (`tools/step0-shaders/src/d3d11.rs`) with its tests.
//!
//! The finished shader depends on more than the Direct3D shader: on 8-bit targets, two-colour blending, the sample mask,
//! the input layout and a missing depth target. [`Variant`] holds exactly those.
use crate::{
    Res,
    bytes::{Reader, Writer},
    depth,
    dxbc::Dxbc,
    formats,
};
use hn_abi::{
    loud_stop,
    pipeline::{Blend, BlendTarget, DepthOutput, InputElement, PipelineDesc, RenderDesc},
};
use objc2_metal::{MTLAttributeFormat, MTLPixelFormat};

/// `D3D11_APPEND_ALIGNED_ELEMENT`
const APPEND: u32 = u32::MAX;

/// One vertex input, by register and with its place worked out.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Element {
    pub register: u32,
    pub slot: u32,
    pub offset: u32,
    /// `MTLAttributeFormat`
    pub format: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelVariant {
    pub sample_mask: u32,
    pub dual_source: bool,
    /// No depth target: the shader's own depth output, if any, is left out.
    pub no_depth: bool,
    /// Targets that store 8-bit colours, one bit each: the shader rounds for them.
    pub unorm8: u32,
}

/// Everything besides the Direct3D shader that changes the converted one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Variant {
    Compute,
    Vertex(Vec<Element>),
    /// A vertex shader whose results go to memory (`lit_particles`).
    Capture(Vec<Element>),
    Pixel(PixelVariant),
}

impl Variant {
    /// For hn-build's workers, and for the names of the converted shaders.
    pub fn write(&self, w: &mut Writer) {
        match self {
            Self::Compute => w.u8(0),
            Self::Vertex(elements) | Self::Capture(elements) => {
                w.u8(if matches!(self, Self::Vertex(_)) {
                    1
                } else {
                    3
                });
                w.len(elements.len());
                for e in elements {
                    for v in [e.register, e.slot, e.offset, e.format, e.step_rate] {
                        w.u32(v);
                    }
                    w.flag(e.per_instance);
                }
            }
            Self::Pixel(p) => {
                w.u8(2);
                w.u32(p.sample_mask);
                w.u32(p.unorm8);
                for v in [p.dual_source, p.no_depth] {
                    w.flag(v);
                }
            }
        }
    }

    pub fn read(r: &mut Reader) -> Res<Self> {
        Ok(match r.u8()? {
            0 => Self::Compute,
            kind @ (1 | 3) => {
                let elements = r.list(|r| {
                    Ok(Element {
                        register: r.u32()?,
                        slot: r.u32()?,
                        offset: r.u32()?,
                        format: r.u32()?,
                        step_rate: r.u32()?,
                        per_instance: r.flag()?,
                    })
                })?;
                match kind {
                    1 => Self::Vertex(elements),
                    _ => Self::Capture(elements),
                }
            }
            2 => Self::Pixel(PixelVariant {
                sample_mask: r.u32()?,
                unorm8: r.u32()?,
                dual_source: r.flag()?,
                no_depth: r.flag()?,
            }),
            n => return Err(format!("variant {n}")),
        })
    }
}

/// One colour target in Metal's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ColorState {
    pub format: u32,
    pub blend: bool,
    pub src: u32,
    pub dst: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub op_alpha: u32,
    pub write_mask: u32,
}

const NO_TARGET: BlendTarget = BlendTarget {
    enable: false,
    src: 0,
    dst: 0,
    op: 0,
    src_alpha: 0,
    dst_alpha: 0,
    op_alpha: 0,
    write_mask: 0,
};

/// Metal has no hull or domain stage, so whoever builds or draws a pipeline that has one stops here, exit code 70
/// (`RenderDesc::hs`). Only Halo 2's lit smoke has them, and [`crate::lit_particles`] turns its draws into other steps
/// before they get here.
pub fn stop_on_tessellation(desc: &RenderDesc) {
    if desc.hs.is_some() || desc.ds.is_some() {
        loud_stop(&format!(
            "a pipeline with a hull or domain shader (hs {:?}, ds {:?}, vs {}, ps {:?})",
            desc.hs, desc.ds, desc.vs, desc.ps
        ));
    }
}

/// The one spelling that equal draws share: two draws with an equal one need the same pipeline. Not the other way round:
/// some that differ here make the same pipeline, such as write mask bits for channels that the target's format has not.
/// The archive's lookup puts many of those together (`Written::key` in `hn-metal/src/archive.rs`).
///
/// Gone are differences that Direct3D ignores or that change neither the shader nor the pipeline: list or strip, blend
/// entries for targets that are not there, one blend entry for all or the same one eight times, blend values that are
/// switched off, sample bits that do not exist, where "append" offsets end up, capital letters in input names.
pub fn canonical(desc: &PipelineDesc) -> PipelineDesc {
    let PipelineDesc::Render(r) = desc else {
        return desc.clone();
    };
    stop_on_tessellation(r);
    let used = r
        .rtv_formats
        .iter()
        .rposition(|f| *f != 0)
        .map_or(0, |i| i + 1);
    let rtv_formats = r.rtv_formats[..used].to_vec();
    let target = |(i, format): (usize, &u32)| match r.blend.targets.get(if r.blend.independent {
        i
    } else {
        0
    }) {
        Some(t) if *format != 0 && t.enable => t.clone(),
        Some(t) if *format != 0 => BlendTarget {
            write_mask: t.write_mask,
            ..NO_TARGET
        },
        _ => NO_TARGET,
    };
    let samples = 1u32
        .checked_shl(r.sample_count)
        .unwrap_or(0)
        .wrapping_sub(1);
    let mut next = [0u32; 32];
    let input_layout = r.input_layout.iter().map(|e| {
        let mut e = InputElement {
            semantic: e.semantic.to_ascii_uppercase(),
            step_rate: if e.per_instance { e.step_rate } else { 0 },
            ..e.clone()
        };
        // An unknown format or slot stays as it is; `check` and the builder name it.
        if let (Ok((_, bytes)), Some(end)) = (
            formats::attribute_format(e.format),
            next.get_mut(e.slot as usize),
        ) {
            if e.offset == APPEND {
                e.offset = end.checked_next_multiple_of(bytes.min(4)).unwrap_or(2049);
            }
            *end = e.offset.saturating_add(bytes);
        }
        e
    });
    PipelineDesc::Render(Box::new(RenderDesc {
        input_layout: input_layout.collect(),
        topology: match r.topology {
            2 | 3 => 2,
            4 | 5 => 4,
            n => n,
        },
        blend: Blend {
            alpha_to_coverage: r.blend.alpha_to_coverage,
            independent: true,
            targets: rtv_formats.iter().enumerate().map(target).collect(),
        },
        rtv_formats,
        sample_mask: if r.sample_mask & samples == samples {
            u32::MAX
        } else {
            r.sample_mask & samples
        },
        depth_output: if depth::is_widened(r.dsv_format) {
            r.depth_output
        } else {
            DepthOutput::Metal
        },
        ..(**r).clone()
    }))
}

/// Blending of one target, without its format. Values Direct3D would refuse are refused here.
fn color(t: &BlendTarget) -> Res<ColorState> {
    if t.write_mask > 15 {
        return Err(format!("write mask {:#x} has bits above 0xf", t.write_mask));
    }
    let mut c = ColorState {
        // Direct3D: R=1 G=2 B=4 A=8. Metal: R=8 G=4 B=2 A=1.
        write_mask: u32::from((t.write_mask as u8).reverse_bits() >> 4),
        ..ColorState::default()
    };
    if t.enable {
        c.blend = true;
        c.src = formats::blend_factor(t.src, false)?.0 as u32;
        c.dst = formats::blend_factor(t.dst, false)?.0 as u32;
        c.op = formats::blend_op(t.op)?.0 as u32;
        c.src_alpha = formats::blend_factor(t.src_alpha, true)?.0 as u32;
        c.dst_alpha = formats::blend_factor(t.dst_alpha, true)?.0 as u32;
        c.op_alpha = formats::blend_op(t.op_alpha)?.0 as u32;
    }
    Ok(c)
}

/// Refuses settings that Direct3D 11 itself refuses, or that would otherwise be dropped without a word. Give it the
/// description as the game made it, before [`canonical`]. The shaders are not needed for any of it.
pub fn check(r: &RenderDesc) -> Res<()> {
    stop_on_tessellation(r);
    if r.ps.is_none() && r.sample_mask != u32::MAX {
        return Err(format!(
            "sample mask {:#x} without a pixel shader: the mask is built into the pixel shader, so it would be lost",
            r.sample_mask
        ));
    }
    if r.rtv_formats.len() > 8 {
        return Err(format!("{} render targets", r.rtv_formats.len()));
    }
    if r.depth_output == DepthOutput::Shader {
        return Err(
            "depth written by the pixel shader is not built: depth bias is a viewport shift".into(),
        );
    }
    if !matches!(r.sample_count, 1 | 2 | 4 | 8) {
        return Err(format!("{} samples", r.sample_count));
    }
    formats::topology(r.topology)?;
    formats::depth_format(r.dsv_format)?;
    // Direct3D reads only the first entry unless blending is independent.
    let read = if r.blend.independent { 8 } else { 1 };
    for (rt, t) in r.blend.targets.iter().take(read).enumerate() {
        color(t).map_err(|e| format!("blend entry {rt}: {e}"))?;
    }
    if let Some(rt) = (0..r.rtv_formats.len()).find(|i| {
        let entry = if r.blend.independent { *i } else { 0 };
        r.rtv_formats[*i] != 0 && r.blend.targets.len() <= entry
    }) {
        return Err(format!("no blend entry for target {rt}"));
    }
    for (i, e) in r.input_layout.iter().enumerate() {
        let name = format!("input element {i} ({}{})", e.semantic, e.index);
        // Direct3D 11.3 functional specification 4.4.6: aligned to its size, at most 4.
        let align = formats::attribute_format(e.format)?.1.min(4);
        if e.offset != APPEND && e.offset > 2048 {
            return Err(format!("{name}: offset {} exceeds 2048", e.offset));
        }
        if e.offset != APPEND && !e.offset.is_multiple_of(align) {
            return Err(format!(
                "{name}: offset {} is not a multiple of {align}",
                e.offset
            ));
        }
        if e.slot >= 32 {
            return Err(format!("{name}: vertex slot {}", e.slot));
        }
        if !e.per_instance && e.step_rate != 0 {
            return Err(format!(
                "{name}: step rate {} on per-vertex data",
                e.step_rate
            ));
        }
        for (j, o) in r.input_layout[..i].iter().enumerate() {
            if o.index == e.index && o.semantic.eq_ignore_ascii_case(&e.semantic) {
                return Err(format!("{name}: the same input as element {j}"));
            }
            if o.slot == e.slot && (o.per_instance, o.step_rate) != (e.per_instance, e.step_rate) {
                return Err(format!(
                    "{name}: slot {} steps differently in element {j}",
                    e.slot
                ));
            }
        }
    }
    Ok(())
}

/// What the pixel shader has to be built for. `r` is canonical.
pub fn pixel_variant(r: &RenderDesc) -> PixelVariant {
    let dual_source = r.blend.targets.first().is_some_and(|t| {
        let f = [t.src, t.dst, t.src_alpha, t.dst_alpha];
        t.enable && f.iter().any(|v| (16..=19).contains(v))
    });
    // DXMT's IsUnorm8RenderTargetFormat.
    let unorm8 = r.rtv_formats.iter().enumerate();
    let unorm8 = unorm8.filter(|(_, f)| matches!(f, 28 | 49 | 61 | 65 | 87 | 88));
    PixelVariant {
        sample_mask: r.sample_mask,
        dual_source,
        no_depth: r.dsv_format == 0,
        unorm8: unorm8.map(|(i, _)| 1 << i).sum(),
    }
}

/// Whether a vertex shader takes this element of a layout, and so whether it is part of the pipeline. `named` says
/// whether the shader has an input of this name and number that comes from a buffer.
///
/// By name, with one exception that the builder makes too (hn-build's `by_register`): Halo 3's HUD turbulence shader
/// calls its position `SV_Position` and is drawn with a layout that says `POSITION`, left bound from an earlier draw.
pub fn takes(e: &InputElement, named: impl Fn(&str, u32) -> bool) -> bool {
    named(&e.semantic, e.index)
        || (e.semantic.eq_ignore_ascii_case("POSITION")
            && !named("POSITION", e.index)
            && named("SV_POSITION", e.index))
}

/// Leaves out of a listed layout what the vertex shader does not take. The graphics layer asks without it (`takes`), so an
/// entry that kept such an element would never be found. The engines bind one layout for a kind of vertex, whatever the
/// shader reads. Refused: a place that says "right behind the one before", which would move.
pub fn as_asked(layout: &mut Vec<InputElement>, vs: &Dxbc) -> Res<()> {
    if layout.iter().any(|e| e.offset == APPEND) {
        return Err(format!("vertex shader {}: a layout without places", vs.id));
    }
    layout.retain(|e| {
        takes(e, |semantic, index| {
            let mut inputs = vs.inputs.iter().filter(|p| p.system_value == 0);
            inputs.any(|p| p.index == index && p.semantic.eq_ignore_ascii_case(semantic))
        })
    });
    Ok(())
}

/// The input layout as the converted vertex shader wants it. Same rules as `CreateInputLayout`. `r` is canonical.
pub fn elements(r: &RenderDesc, vs: &Dxbc) -> Res<Vec<Element>> {
    elements_drawn(r, vs, None)
}

/// The same for a draw with this pixel shader. The layout may leave out an input that only fills registers the pixel
/// shader never reads: Direct3D does not look at that while it draws, and no value would change the picture. The
/// converted shader leaves those registers undefined. A position is never left out.
///
/// Halo CE has one: glass without a light map, drawn with the vertex shader for glass with one (c19e2b).
pub fn elements_drawn(r: &RenderDesc, vs: &Dxbc, ps: Option<&Dxbc>) -> Res<Vec<Element>> {
    let mut out: Vec<Element> = vec![];
    for e in &r.input_layout {
        let (format, _) = formats::attribute_format(e.format)?;
        let mut inputs = vs.inputs.iter();
        let input =
            inputs.find(|p| p.index == e.index && p.semantic.eq_ignore_ascii_case(&e.semantic));
        if let Some(p) = input {
            if format == MTLAttributeFormat::Invalid {
                return Err(format!(
                    "vertex shader {} reads {}{}: there is no vertex input for DXGI_FORMAT {}",
                    vs.id, p.semantic, p.index, e.format
                ));
            }
            out.push(Element {
                register: p.register,
                slot: e.slot,
                offset: e.offset,
                format: format.0 as u32,
                per_instance: e.per_instance,
                step_rate: if e.per_instance { e.step_rate } else { 1 },
            });
        }
    }
    for p in vs.inputs.iter().filter(|p| p.system_value == 0) {
        let unseen = |ps: &Dxbc| {
            // The hardware itself reads a position and whatever else has a meaning of its own.
            let own =
                |o: &u32| (vs.outputs.iter()).any(|p| p.register == *o && p.system_value != 0);
            let read =
                |o: &u32| own(o) || ps.inputs.iter().any(|i| i.register == *o && i.used != 0);
            vs.handed_on(p.register)
                .is_some_and(|to| !to.iter().any(read))
        };
        if !out.iter().any(|e| e.register == p.register) && !ps.is_some_and(unseen) {
            let (name, n) = (&p.semantic, p.index);
            return Err(format!(
                "vertex shader {} needs {name}{n}, which the input layout does not give",
                vs.id
            ));
        }
    }
    Ok(out)
}

/// A target without alpha reads it as 1 (Direct3D's `X8` formats). Metal stores one, so the colour factors that would
/// read it are replaced by what they are worth then.
pub fn without_target_alpha(t: &BlendTarget) -> BlendTarget {
    const ZERO: u32 = 1;
    const ONE: u32 = 2;
    let fixed = |factor| match factor {
        7 => ONE,       // DEST_ALPHA
        8 | 11 => ZERO, // INV_DEST_ALPHA, SRC_ALPHA_SAT
        f => f,
    };
    BlendTarget {
        src: fixed(t.src),
        dst: fixed(t.dst),
        ..t.clone()
    }
}

/// Colour targets for Metal. `written` is the mask of targets the pixel shader writes: Direct3D leaves the others
/// untouched, so nothing is written there. `r` is canonical.
pub fn colors(r: &RenderDesc, written: u32) -> Res<Vec<ColorState>> {
    let targets = r.rtv_formats.iter().zip(&r.blend.targets).enumerate();
    let one = |(rt, (f, t)): (usize, (&u32, &BlendTarget))| {
        let format = formats::color_format(*f)?;
        let t = &match *f {
            88 | 93 => without_target_alpha(t),
            _ => t.clone(),
        };
        let mut c = if format == MTLPixelFormat::Invalid || written & (1 << rt) == 0 {
            ColorState::default()
        } else {
            color(t).map_err(|e| format!("target {rt}: {e}"))?
        };
        c.format = format.0 as u32;
        Ok(c)
    };
    targets.map(one).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::dxbc::{Param, Stage};
    use hn_abi::pipeline::ShaderId;
    use objc2_metal::MTLBlendFactor;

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

    pub(crate) fn good() -> RenderDesc {
        RenderDesc {
            vs: ShaderId([1; 16]),
            hs: None,
            ds: None,
            ps: Some(ShaderId([2; 16])),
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
            depth_output: DepthOutput::Metal,
        }
    }

    fn one_spelling(r: &RenderDesc) -> RenderDesc {
        match canonical(&PipelineDesc::Render(Box::new(r.clone()))) {
            PipelineDesc::Render(r) => *r,
            PipelineDesc::Compute(_) => unreachable!(),
        }
    }

    /// Spoil one thing in a good pipeline: `check` has to refuse it and say why.
    fn refused(says: &str, spoil: impl Fn(&mut RenderDesc)) {
        check(&good()).expect("the unspoiled pipeline is fine");
        let mut r = good();
        spoil(&mut r);
        let why = check(&r).expect_err(says);
        assert!(why.contains(says), "wanted \"{says}\", got \"{why}\"");
    }

    fn accepted(change: impl Fn(&mut RenderDesc)) {
        let mut r = good();
        change(&mut r);
        check(&r).expect("legal in Direct3D 11");
    }

    #[test]
    fn what_direct3d_ignores_makes_no_new_pipeline() {
        let same = |change: &dyn Fn(&mut RenderDesc)| {
            let mut r = good();
            change(&mut r);
            assert_eq!(one_spelling(&r), one_spelling(&good()));
        };
        same(&|r| r.topology = 5);
        same(&|r| r.rtv_formats.extend([0, 0]));
        same(&|r| r.sample_mask = 1); // one sample, and its bit is set
        same(&|r| r.input_layout[1].offset = APPEND);
        same(&|r| r.input_layout[0].semantic = "Position".into());
        same(&|r| r.depth_output = DepthOutput::Metal);
        same(&|r| {
            r.blend.independent = true;
            r.blend.targets = vec![r.blend.targets[0].clone(); 8];
            r.blend.targets[1].write_mask = 7; // no target there
            r.blend.targets[5].enable = false;
        });
        let again = one_spelling(&good());
        assert_eq!(one_spelling(&again), again, "it is its own spelling");
        check(&again).unwrap();
    }

    #[test]
    fn what_matters_makes_a_new_pipeline() {
        let base = one_spelling(&good());
        let differs = |change: &dyn Fn(&mut RenderDesc)| {
            let mut r = good();
            change(&mut r);
            assert_ne!(one_spelling(&r), base);
        };
        differs(&|r| r.topology = 3);
        differs(&|r| r.ps = None);
        differs(&|r| r.rtv_formats[2] = 11);
        differs(&|r| r.dsv_format = 0);
        differs(&|r| r.sample_mask = 0);
        differs(&|r| r.input_layout[1].offset = 16);
        differs(&|r| r.input_layout[1].slot = 1);
        differs(&|r| r.blend.targets[0].write_mask = 15);
        differs(&|r| r.blend.targets[0].enable = false);
        differs(&|r| r.blend.alpha_to_coverage = true);
        differs(&|r| r.depth_output = DepthOutput::Shader);
    }

    #[test]
    fn the_variant_follows_the_pipeline() {
        let v = |change: &dyn Fn(&mut RenderDesc)| {
            let mut r = good();
            change(&mut r);
            pixel_variant(&one_spelling(&r))
        };
        let base = PixelVariant {
            sample_mask: u32::MAX,
            dual_source: false,
            no_depth: false,
            unorm8: 1,
        };
        assert_eq!(v(&|_| {}), base);
        assert_eq!(
            v(&|r| r.rtv_formats[2] = 87),
            PixelVariant {
                unorm8: 0b101,
                ..base
            }
        );
        assert_eq!(
            v(&|r| r.rtv_formats[2] = 88),
            PixelVariant {
                unorm8: 0b101,
                ..base
            }
        );
        assert_eq!(
            v(&|r| r.blend.targets[0].dst = 17),
            PixelVariant {
                dual_source: true,
                ..base
            }
        );
        assert_eq!(
            v(&|r| r.dsv_format = 0),
            PixelVariant {
                no_depth: true,
                ..base
            }
        );
        assert_eq!(
            v(&|r| r.sample_mask = 2),
            PixelVariant {
                sample_mask: 0,
                ..base
            }
        );
    }

    #[test]
    fn write_mask_is_mirrored() {
        let c = colors(&one_spelling(&good()), 0b001).unwrap();
        assert_eq!(c[0].write_mask, 8); // red only
        assert_eq!(c[0].src_alpha, MTLBlendFactor::BlendAlpha.0 as u32);
        assert_eq!(c[1].format, 0);
        assert!(!c[2].blend && c[2].write_mask == 0); // the shader does not write it
    }

    #[test]
    fn write_masks_above_15_are_refused() {
        for mask in 0..=15 {
            accepted(|r| r.blend.targets[0].write_mask = mask);
        }
        for mask in [16, 0x1f0, 0xff, u32::MAX] {
            refused("bits above", |r| r.blend.targets[0].write_mask = mask);
            // Also where the check was not called.
            let mut r = good();
            r.blend.targets[0].write_mask = mask;
            assert!(colors(&one_spelling(&r), 1).is_err());
        }
        // Also in an entry whose target the shader never writes.
        refused("blend entry 1", |r| {
            r.blend.independent = true;
            let mut second = r.blend.targets[0].clone();
            second.write_mask = 16;
            r.blend.targets.push(second);
        });
    }

    #[test]
    fn settings_that_would_get_lost_are_refused() {
        for mask in [0, 1, 0xffff] {
            refused("without a pixel shader", |r| {
                r.ps = None;
                r.sample_mask = mask;
            });
            accepted(|r| r.sample_mask = mask);
        }
        accepted(|r| r.ps = None);
        refused("no blend entry for target 2", |r| {
            r.blend.independent = true;
            r.blend.targets = vec![r.blend.targets[0].clone(); 2];
        });
        refused("not built", |r| r.depth_output = DepthOutput::Shader);
        refused("3 samples", |r| r.sample_count = 3);
        refused("9 render targets", |r| r.rtv_formats = vec![28; 9]);
        refused("TOPOLOGY 35", |r| r.topology = 35);
        refused("no depth mapping", |r| r.dsv_format = 46);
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
    fn misaligned_and_double_inputs_are_refused() {
        refused("exceeds 2048", |r| r.input_layout[1].offset = u32::MAX - 1);
        refused("not a multiple of 4", |r| r.input_layout[1].offset = 14);
        refused("not a multiple of 2", |r| {
            r.input_layout[1] = element("TEXCOORD", 54, 13)
        }); // R16_FLOAT
        accepted(|r| r.input_layout[1] = element("TEXCOORD", 54, 14));
        accepted(|r| r.input_layout[1] = element("TEXCOORD", 61, 13)); // R8_UNORM
        accepted(|r| r.input_layout[1].offset = APPEND);
        refused("the same input as element 0", |r| {
            r.input_layout.push(element("position", 6, 16))
        });
        accepted(|r| {
            r.input_layout.push(element("POSITION", 6, 16));
            r.input_layout[2].index = 1;
        });
        refused("vertex slot 32", |r| r.input_layout[1].slot = 32);
        refused("no vertex mapping", |r| r.input_layout[0].format = 88);
    }

    #[test]
    fn step_rates_follow_direct3d() {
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
    fn a_target_without_alpha_never_reads_it() {
        let mut r = good();
        r.rtv_formats = vec![93];
        let t = &mut r.blend.targets[0];
        (t.src, t.dst, t.write_mask) = (7, 8, 15); // DEST_ALPHA, INV_DEST_ALPHA
        check(&r).unwrap();
        let made = colors(&r, 1).unwrap().remove(0);
        assert_eq!(made.format, MTLPixelFormat::BGRA8Unorm_sRGB.0 as u32);
        assert_eq!(made.src, MTLBlendFactor::One.0 as u32);
        assert_eq!(made.dst, MTLBlendFactor::Zero.0 as u32);
    }

    #[test]
    fn a_vertex_format_25_nobody_reads_is_skipped_and_one_that_is_read_is_refused() {
        let mut r = good();
        let mut weight = element("BLENDWEIGHT", 25, APPEND);
        (weight.slot, weight.index) = (2, 1);
        r.input_layout.push(weight);
        check(&r).unwrap();
        let canonical = one_spelling(&r);
        assert_eq!(canonical.input_layout[2].offset, 0);
        let input = |semantic: &str, index, register| Param {
            semantic: semantic.into(),
            index,
            system_value: 0,
            component: 3,
            register,
            mask: 15,
            used: 15,
        };
        let mut vs = Dxbc {
            id: ShaderId([1; 16]),
            stage: Stage::Vertex,
            version: 0x1_0050,
            inputs: vec![input("POSITION", 0, 0), input("TEXCOORD", 0, 1)],
            outputs: vec![],
            chunks: vec![],
        };
        let made = elements(&canonical, &vs).unwrap();
        assert_eq!(made.len(), 2);
        assert!(made.iter().all(|e| e.slot == 0));
        vs.inputs.push(input("BLENDWEIGHT", 1, 2));
        assert!(
            elements(&canonical, &vs)
                .unwrap_err()
                .contains("DXGI_FORMAT 25")
        );
    }

    #[test]
    fn a_listed_layout_has_only_what_the_shader_takes() {
        let input = |semantic: &str, index, system_value| Param {
            semantic: semantic.into(),
            index,
            system_value,
            component: 3,
            register: 0,
            mask: 15,
            used: 15,
        };
        let left = |inputs| {
            let vs = Dxbc {
                id: ShaderId([1; 16]),
                stage: Stage::Vertex,
                version: 0x1_0050,
                inputs,
                outputs: vec![],
                chunks: vec![],
            };
            let mut layout = vec![element("POSITION", 6, 0), element("TEXCOORD", 34, 12)];
            as_asked(&mut layout, &vs).unwrap();
            layout.iter().map(|e| e.offset).collect::<Vec<_>>()
        };
        // Halo 3's water makes its own vertices from their number.
        assert!(left(vec![input("SV_VertexID", 0, 6)]).is_empty());
        assert_eq!(left(vec![input("TexCoord", 0, 0)]), [12]);
        assert!(left(vec![input("TEXCOORD", 1, 0)]).is_empty());
        assert_eq!(left(vec![input("SV_Position", 0, 0)]), [0]);
        assert_eq!(
            left(vec![input("POSITION", 0, 0), input("TEXCOORD", 0, 0)]),
            [0, 12]
        );
    }

    /// A shader that copies inputs 0 and 6 to outputs 0 and 5, and a pixel shader that reads neither. Only the place on
    /// the screen decides whether the missing input is seen.
    #[test]
    fn a_draw_without_the_position_is_refused() {
        let param = |semantic: &str, register, system_value| Param {
            semantic: semantic.into(),
            index: 0,
            system_value,
            component: 3,
            register,
            mask: 15,
            used: 15,
        };
        let code = [
            0x1_0050,
            13, // the version and how many words
            0x0500_0036,
            0x0010_20f2,
            0,
            0x0010_1e46,
            0, // mov o0, v0
            0x0500_0036,
            0x0010_20f2,
            5,
            0x0010_1e46,
            6,           // mov o5, v6
            0x0100_003e, // ret
        ];
        let code: Vec<u8> = code.iter().flat_map(|w: &u32| w.to_le_bytes()).collect();
        let shader = |inputs, outputs| Dxbc {
            id: ShaderId([1; 16]),
            stage: Stage::Vertex,
            version: 0x1_0050,
            inputs,
            outputs,
            chunks: vec![(*b"SHEX", &code)],
        };
        let vs = |place| {
            let out = vec![param("SV_Position", 0, place), param("TEXCOORD", 5, 0)];
            shader(vec![param("POSITION", 0, 0), param("TEXCOORD", 6, 0)], out)
        };
        let ps = shader(vec![], vec![]);
        let mut r = good();
        r.input_layout = vec![element("POSITION", 6, 0)];
        assert_eq!(elements_drawn(&r, &vs(1), Some(&ps)).unwrap().len(), 1);
        r.input_layout.clear();
        let refused = elements_drawn(&r, &vs(1), Some(&ps)).unwrap_err();
        assert!(refused.contains("POSITION0"), "{refused}");
        assert!(elements_drawn(&r, &vs(0), Some(&ps)).unwrap().is_empty());
    }
}
