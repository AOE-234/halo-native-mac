//! Halo 2's lit smoke: the only draws of the seven games with a hull and a domain shader that are ever made.
//!
//! Metal has no such stages, so one draw of the game becomes three steps, all built ahead:
//!
//! 1. *capture*: the game's vertex shader, converted like any other but called by a kernel, with its results written to
//!    memory ([`capture`]). A vertex function that only writes would do, but Metal's archives do not keep those;
//! 2. *expand*: a kernel that does the hull shader's rounding once per triangle and the domain shader once per point
//!    ([`expand`], `offline/hn-h2-pipelines/src/lit_particles.metal`);
//! 3. *draw*: the game's pixel shader, blending and targets, fed with those points ([`draw`]).
//!
//! The list builder and the Direct3D layer both take the descriptions from here, so they cannot disagree. Any other hull
//! or domain shader is refused with its name.
use crate::{Res, sha256::sha256, state::canonical};
use hn_abi::pipeline::{
    Blend, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use std::collections::HashMap;

// `HULL`, `PROJECTED`, `WORLD` and `PAIRS`: the names of the game's shaders lie in its own folder.
include!("../../hn-h2/src/lit_names.rs");

/// The first register of a corner in memory, how many follow, and the bytes of one corner or one point.
pub const FIRST_REGISTER: u32 = 1;
pub const REGISTERS: u32 = 7;
pub const VERTEX: usize = 16 * REGISTERS as usize;
/// The corners of one puff of smoke. The vertex shaders look each up by its number in a row that has room for eight.
pub const SHAPE: usize = 8;
/// Where the captured results go: DXMT's converter has the place built in.
pub const AT_CAPTURED: usize = 20;
/// The hull shader's limit, the points of a triangle cut that often, and the corners of its small triangles.
pub const MOST: usize = 9;
pub const POINTS: usize = 75;
pub const CORNERS: usize = 363;

pub const CAPTURE: &str = "h2_lit_capture";
pub const EXPAND: &str = "h2_lit_expand";
pub const DRAW: &str = "h2_lit_draw";

fn own(name: &str) -> ShaderId {
    let digest = sha256(format!("hn-h2/lit-particles/v2/{name}").as_bytes());
    let mut id = [0; 16];
    id.copy_from_slice(&digest.0[..16]);
    ShaderId(id)
}
/// The names our own two shaders have in a pipeline's description.
pub fn expand_id() -> ShaderId {
    own(EXPAND)
}
pub fn draw_id() -> ShaderId {
    own(DRAW)
}

/// Whether the domain shader projects, for the lit draws. Every other pair is refused.
pub fn projects(r: &RenderDesc) -> Res<bool> {
    let pair = |ps| PAIRS.contains(&(r.vs, ps));
    match (r.hs, r.ds) {
        (Some(HULL), Some(ds @ (PROJECTED | WORLD))) if r.ps.is_some_and(pair) => Ok(ds == WORLD),
        _ => Err(format!(
            "a pipeline with an unknown hull or domain shader (hs {}, ds {}, vs {}, ps {})",
            said(r.hs),
            said(r.ds),
            r.vs,
            said(r.ps)
        )),
    }
}
fn said(id: Option<ShaderId>) -> String {
    id.map_or("none".into(), |id| id.to_string())
}

/// Step 1. The input layout is built in, so it is part of the name.
pub fn capture(r: &RenderDesc) -> PipelineDesc {
    let PipelineDesc::Render(c) = canonical(&captured(r)) else {
        unreachable!("a description keeps its kind")
    };
    let mut name = format!("{CAPTURE}/{}", c.vs);
    for e in &c.input_layout {
        let step = if e.per_instance { e.step_rate } else { 0 };
        let InputElement {
            semantic,
            index,
            format,
            slot,
            offset,
            ..
        } = e;
        name += &format!("/{semantic}{index}:{format}:{slot}:{offset}:{step}");
    }
    PipelineDesc::Compute(ComputeDesc { cs: own(&name) })
}
/// How the converter is asked for step 1's shader: a draw with nowhere to draw.
pub fn captured(r: &RenderDesc) -> PipelineDesc {
    PipelineDesc::Render(Box::new(RenderDesc {
        vs: r.vs,
        hs: None,
        ds: None,
        ps: None,
        input_layout: r.input_layout.clone(),
        topology: 1,
        rtv_formats: vec![],
        dsv_format: 0,
        sample_count: 1,
        sample_mask: u32::MAX,
        blend: Blend {
            alpha_to_coverage: false,
            independent: true,
            targets: vec![],
        },
        depth_output: DepthOutput::Metal,
    }))
}
pub fn is_captured(r: &RenderDesc) -> bool {
    r.ps.is_none() && r.dsv_format == 0 && r.rtv_formats.iter().all(|f| *f == 0)
}
/// Step 2, the same for both domain shaders.
pub fn expand() -> PipelineDesc {
    PipelineDesc::Compute(ComputeDesc { cs: expand_id() })
}
/// Step 3: the game's draw with our vertex shader, which reads no vertex buffers.
pub fn draw(r: &RenderDesc) -> PipelineDesc {
    PipelineDesc::Render(Box::new(RenderDesc {
        vs: draw_id(),
        hs: None,
        ds: None,
        input_layout: vec![],
        topology: 4,
        ..r.clone()
    }))
}

/// A triangle cut into `n` parts a side, as Direct3D's "integer" partitioning does: rings that lose two parts a side
/// each, joined in the order of the parts' middles. Weights of the three corners; every three make one triangle.
fn triangles(n: usize) -> Vec<[f32; 3]> {
    let point = |side: usize, parts: usize, i: usize| {
        let inset = (n - parts) as f32 / (3 * n) as f32;
        let mut p = [inset; 3];
        p[side] += (parts - i) as f32 / n as f32;
        p[(side + 1) % 3] += i as f32 / n as f32;
        p
    };
    let (mut out, mut parts) = (vec![], n);
    while parts >= 2 {
        let inside = parts - 2;
        for side in 0..3 {
            let (mut i, mut j) = (0, 0);
            while i < parts || j < inside {
                let (outer, inner) = (point(side, parts, i), point(side, inside, j));
                if j == inside || (i < parts && (2 * i + 1) * inside <= (2 * j + 1) * parts) {
                    i += 1;
                    out.extend([outer, inner, point(side, parts, i)]);
                } else {
                    j += 1;
                    out.extend([outer, inner, point(side, inside, j)]);
                }
            }
        }
        parts = inside;
    }
    if parts == 1 {
        out.extend([point(0, 1, 0), point(2, 1, 0), point(1, 1, 0)]);
    }
    out
}

/// What the kernel and the vertex shader look up, one row for each number of parts from 0 (nothing is drawn).
pub struct Cuts {
    /// `(MOST + 1) * POINTS` weights; the fourth number is not used.
    pub points: Vec<[f32; 4]>,
    /// `(MOST + 1) * CORNERS` numbers of points; `u16::MAX` where a row has no more triangles.
    pub corners: Vec<u16>,
}
pub fn cuts() -> Cuts {
    let mut made = Cuts {
        points: vec![[0.0; 4]; (MOST + 1) * POINTS],
        corners: vec![u16::MAX; (MOST + 1) * CORNERS],
    };
    for n in 1..=MOST {
        // Points that lie on each other may differ in the last bit.
        let mut known: HashMap<[i32; 3], u16> = HashMap::new();
        for (i, p) in triangles(n).into_iter().enumerate() {
            let next = known.len();
            let near = p.map(|v| (v * 65536.0).round() as i32);
            let number = *known.entry(near).or_insert(next as u16);
            made.points[n * POINTS + usize::from(number)] = [p[0], p[1], p[2], 0.0];
            made.corners[n * CORNERS + i] = number;
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::good;

    fn lit(ds: ShaderId) -> RenderDesc {
        RenderDesc {
            vs: PAIRS[0].0,
            hs: Some(HULL),
            ds: Some(ds),
            ps: Some(PAIRS[0].1),
            topology: 35,
            ..good()
        }
    }

    #[test]
    fn every_cut_covers_the_triangle_once_clockwise() {
        let cuts = cuts();
        assert!(cuts.corners[..CORNERS].iter().all(|c| *c == u16::MAX));
        for (n, (count, points)) in [
            (1, 3),
            (6, 7),
            (13, 12),
            (24, 19),
            (37, 27),
            (54, 37),
            (73, 48),
            (96, 61),
            (121, 75),
        ]
        .into_iter()
        .enumerate()
        {
            let n = n + 1;
            let row = &cuts.corners[n * CORNERS..][..CORNERS];
            let used: Vec<usize> = row
                .iter()
                .take_while(|c| **c != u16::MAX)
                .map(|c| usize::from(*c))
                .collect();
            assert_eq!(used.len(), 3 * count);
            assert!(row[used.len()..].iter().all(|c| *c == u16::MAX));
            assert_eq!(used.iter().max(), Some(&(points - 1)), "{n} parts");
            let mut area = 0.0;
            for t in used.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| cuts.points[n * POINTS + i]);
                for p in [a, b, c] {
                    assert!(p.iter().all(|v| *v >= 0.0));
                    assert!((p[0] + p[1] + p[2] - 1.0).abs() < 1e-6);
                }
                let twice = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
                assert!(twice < 0.0);
                area -= twice;
            }
            assert!((area - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn a_lit_draw_becomes_three_that_an_archive_can_hold() {
        assert_eq!(
            (projects(&lit(PROJECTED)), projects(&lit(WORLD))),
            (Ok(false), Ok(true))
        );
        let r = lit(WORLD);
        let steps = [capture(&r), expand(), draw(&r)];
        for step in &steps {
            assert_eq!(canonical(&canonical(step)), canonical(step));
        }
        let PipelineDesc::Render(c) = captured(&r) else {
            panic!("no vertex shader")
        };
        assert!(is_captured(&c) && c.vs == r.vs && c.input_layout == r.input_layout);
        // Another vertex shader or another layout is another kernel.
        let mut other = r.clone();
        other.vs = PAIRS[1].0;
        assert_ne!(capture(&other), steps[0]);
        let mut other = r.clone();
        other.input_layout[0].offset += 4;
        assert_ne!(capture(&other), steps[0]);
        let PipelineDesc::Render(d) = &steps[2] else {
            panic!("no pixel shader")
        };
        assert!(!is_captured(d) && d.vs == draw_id() && d.input_layout.is_empty());
        assert_eq!(
            (d.ps, &d.blend, &d.rtv_formats, d.dsv_format),
            (r.ps, &r.blend, &r.rtv_formats, r.dsv_format)
        );
        assert!(!is_captured(&good()));
    }

    #[test]
    fn anything_else_is_refused_by_name() {
        let other = ShaderId([0xab; 16]);
        for change in [
            &(|r: &mut RenderDesc| r.hs = Some(ShaderId([0xab; 16]))) as &dyn Fn(&mut RenderDesc),
            &|r| r.ds = Some(ShaderId([0xab; 16])),
            &|r| r.vs = ShaderId([0xab; 16]),
            &|r| r.ps = Some(ShaderId([0xab; 16])),
        ] {
            let mut r = lit(WORLD);
            change(&mut r);
            assert!(projects(&r).unwrap_err().contains(&other.to_string()));
        }
        // The pixel shader of the other pass.
        let mixed = RenderDesc {
            ps: Some(PAIRS[1].1),
            ..lit(WORLD)
        };
        assert!(projects(&mixed).is_err());
        assert!(projects(&good()).is_err());
    }
}
