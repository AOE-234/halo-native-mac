//! The list being built: one entry per different pipeline, with the rules that asked for it.
use crate::map::Kind;
use crate::rules::{Rule, camera_targets};
use crate::tables::{DepthMode, Fixed, Stencil};
use hn_abi::pipeline::{
    Blend, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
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

    pub fn merge(&mut self, other: Self) {
        for (desc, uses) in other.pipelines {
            self.pipelines.entry(desc).or_default().merge(uses);
        }
        for (why, n) in other.skipped {
            *self.skipped.entry(why).or_default() += n;
        }
    }
}
