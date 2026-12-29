//! The list being built: one entry per different pipeline, with the rules that asked for it.
use crate::map::{Kind, Result};
use crate::rules::{Rule, camera_targets};
use crate::tables::{DepthMode, Fixed, Stencil};
use crate::tags::Codes;
use hn_abi::pipeline::{
    Blend, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use hn_shaders::{dxbc::Dxbc, state};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Everything a pass fixes about a draw apart from the shaders and the mesh.
#[derive(Clone, Copy)]
pub struct Pass<'a> {
    pub rule: Rule,
    pub targets: &'a [u32],
    /// 0: no depth buffer.
    pub depth: u32,
    pub masks: [u8; 4],
    pub depth_modes: &'a [DepthMode],
    pub stencils: &'a [Option<Stencil>],
}

pub struct Draw {
    pub vs: ShaderId,
    pub ps: Option<ShaderId>,
    pub layout: Vec<InputElement>,
    pub topology: u32,
}

#[derive(Default)]
pub struct Uses {
    pub rules: BTreeSet<Rule>,
    pub kinds: BTreeSet<Kind>,
    pub fixed: BTreeSet<Fixed>,
    /// One bit per map.
    pub maps: u64,
}

impl Uses {
    pub fn merge(&mut self, other: Self) {
        self.rules.extend(other.rules);
        self.kinds.extend(other.kinds);
        self.fixed.extend(other.fixed);
        self.maps |= other.maps;
    }
}

#[derive(Default)]
pub struct List {
    pub pipelines: HashMap<PipelineDesc, Uses>,
    /// Combinations a rule tried and the engine cannot draw, by reason.
    pub skipped: BTreeMap<String, u64>,
    /// This map's scripts have a texture camera, which looks at the scene too.
    pub texture_camera: bool,
}

impl List {
    pub fn skip(&mut self, why: String) {
        *self.skipped.entry(why).or_default() += 1;
    }

    pub fn compute(&mut self, cs: ShaderId, kind: Kind) {
        let uses = self
            .pipelines
            .entry(PipelineDesc::Compute(ComputeDesc { cs }))
            .or_default();
        uses.rules.insert(Rule::Compute);
        uses.kinds.insert(kind);
    }

    pub fn add(&mut self, kind: Kind, draw: &Draw, pass: &Pass<'_>, blend: Blend) {
        if let Some(targets) = camera_targets(pass).filter(|_| self.texture_camera) {
            let rule = Rule::TextureCamera;
            let seen = Pass {
                rule,
                targets,
                ..*pass
            };
            self.insert(kind, draw, &seen, blend.clone());
        }
        self.insert(kind, draw, pass, blend);
    }

    fn insert(&mut self, kind: Kind, draw: &Draw, pass: &Pass<'_>, blend: Blend) {
        let desc = PipelineDesc::Render(Box::new(RenderDesc {
            vs: draw.vs,
            hs: None,
            ds: None,
            ps: draw.ps,
            input_layout: draw.layout.clone(),
            topology: draw.topology,
            rtv_formats: pass.targets.to_vec(),
            dsv_format: pass.depth,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend,
            // Biased 24-bit depth too: hn-shaders shifts the viewport for it (`depth::metal_bias`) and refuses, by name,
            // to build the variant whose pixel shader works out the depth. No draw asks for that one.
            depth_output: DepthOutput::Metal,
        }));
        let uses = self.pipelines.entry(desc).or_default();
        uses.rules.insert(pass.rule);
        uses.kinds.insert(kind);
        for mode in pass.depth_modes {
            let (bias, depth) = mode.state(pass.depth);
            for &stencil in pass.stencils {
                uses.fixed.insert(Fixed {
                    bias,
                    depth,
                    stencil,
                });
            }
        }
    }

    /// Marks every pipeline as used by one map.
    pub fn stamp(&mut self, map: usize) {
        assert!(map < 64, "one bit for each map");
        for uses in self.pipelines.values_mut() {
            uses.maps |= 1 << map;
        }
    }

    /// Every layout as the graphics layer asks for it. Two entries may become one.
    pub fn as_asked(&mut self, codes: &Codes) -> Result<()> {
        for (mut desc, uses) in std::mem::take(&mut self.pipelines) {
            // A text shader without bytes is named elsewhere.
            if let PipelineDesc::Render(r) = &mut desc
                && let Some(code) = codes.get(&r.vs)
            {
                state::as_asked(&mut r.input_layout, &Dxbc::parse(code)?)?;
            }
            self.pipelines.entry(desc).or_default().merge(uses);
        }
        Ok(())
    }

    pub fn merge(&mut self, other: Self) {
        for (desc, uses) in other.pipelines {
            self.pipelines.entry(desc).or_default().merge(uses);
        }
        for (why, n) in other.skipped {
            *self.skipped.entry(why).or_default() += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::dxbc::container;

    /// A vertex shader with these inputs from its buffers, or, without any, one that works from the number of the vertex.
    fn code(inputs: &[&str]) -> Vec<u8> {
        let all: Vec<_> = match inputs {
            [] => vec![("SV_VertexID", 6u32)],
            some => some.iter().map(|n| (*n, 0)).collect(),
        };
        let mut names = vec![];
        let mut signature = [all.len() as u32, 8].map(u32::to_le_bytes).concat();
        for (register, (name, system)) in (0u32..).zip(&all) {
            let at = (8 + 24 * all.len() + names.len()) as u32;
            let line = [at, 0, *system, 3, register, 0xf0f];
            signature.extend(line.map(u32::to_le_bytes).concat());
            names.extend(name.bytes().chain([0]));
        }
        signature.extend(names);
        let shex = [0x1_0050u32, 2].map(u32::to_le_bytes).concat();
        container(&[(*b"ISGN", &signature), (*b"SHEX", &shex)])
    }

    /// The engine binds one layout for a kind of vertex, and the graphics layer asks without what the shader leaves
    /// unread. Until 28 December 2026 such entries were listed whole, and no draw could find them.
    #[test]
    fn a_layout_is_listed_as_it_is_asked_for() {
        let element = |semantic: &str, offset| InputElement {
            semantic: semantic.into(),
            index: 0,
            format: 16,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        };
        let whole = vec![element("POSITION", 0), element("TEXCOORD", 8)];
        let (some, none) = (code(&["TEXCOORD"]), code(&[]));
        let codes: Codes = [some, none]
            .into_iter()
            .map(|c| (Dxbc::parse(&c).unwrap().id, c))
            .collect();
        let mut list = List::default();
        let mut wanted = HashMap::new();
        for (map, (id, code)) in codes.iter().enumerate() {
            let read = &Dxbc::parse(code).unwrap().inputs[0].semantic;
            // The same shader comes with two layouts: they are one question, on both maps.
            let short = whole[1..].to_vec();
            for (bit, layout) in [(0, &whole), (2, &short)] {
                let draw = Draw {
                    vs: *id,
                    ps: None,
                    layout: layout.clone(),
                    topology: 4,
                };
                let pass = Pass {
                    rule: Rule::Water,
                    targets: &[],
                    depth: 20,
                    masks: [15; 4],
                    depth_modes: &[],
                    stencils: &[],
                };
                let mut one = List::default();
                let blend = crate::tables::blend(0, [15; 4], false);
                one.add(Kind(*b"rmw "), &draw, &pass, blend);
                one.stamp(map + bit);
                list.merge(one);
            }
            let left = if read == "TEXCOORD" { short } else { vec![] };
            wanted.insert(*id, (left, 0b101 << map));
        }
        assert_eq!(list.pipelines.len(), 4);
        list.as_asked(&codes).unwrap();
        assert_eq!(list.pipelines.len(), 2);
        for (desc, uses) in &list.pipelines {
            let PipelineDesc::Render(r) = desc else {
                panic!("not a draw")
            };
            assert_eq!((r.input_layout.clone(), uses.maps), wanted[&r.vs]);
        }
    }
}
