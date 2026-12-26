//! Compares a finished list with Step 0's captures. The captures test the list and never add to it.
use crate::map::Result;
use crate::tables::{Bias, Depth, Fixed, Stencil};
use crate::tags::shader_id;
use hn_abi::pipeline::{
    Blend, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Deserialize)]
struct Combined {
    pipelines: Vec<Combination>,
}

/// One of the 391: what it is, and the captured states it was combined from.
#[derive(Deserialize)]
struct Combination {
    compute: Option<String>,
    vertex: Option<String>,
    pixel: Option<String>,
    #[serde(default)]
    layout: Vec<InputElement>,
    blend: Option<Blend>,
    #[serde(default)]
    targets: Vec<Option<(u32, u32)>>,
    depth_target: Option<(u32, u32)>,
    states: Vec<(String, u32)>,
}

#[derive(Deserialize)]
struct Capture {
    states: Vec<State>,
    input_layouts: Vec<Layout>,
}

#[derive(Deserialize)]
struct Layout {
    elements: Vec<InputElement>,
}

#[derive(Deserialize)]
struct State {
    id: u32,
    #[serde(default)]
    topology: u32,
    input_layout: Option<usize>,
    vertex: Option<String>,
    pixel: Option<String>,
    geometry: Option<String>,
    hull: Option<String>,
    domain: Option<String>,
    compute: Option<String>,
    #[serde(default)]
    sample_mask: u32,
    rasterizer: Option<Rasterizer>,
    blend: Option<Blend>,
    depth_stencil: Option<DepthStencil>,
    #[serde(default)]
    targets: Vec<Option<Target>>,
    depth_target: Option<Target>,
}

#[derive(Deserialize)]
struct Target {
    view_format: u32,
    samples: u32,
}

#[derive(Deserialize)]
struct Rasterizer {
    fill: u32,
    cull: u32,
    front_ccw: bool,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_bias: f32,
    depth_clip: bool,
    scissor: bool,
    multisample: bool,
    line_aa: bool,
}

#[derive(Deserialize)]
struct DepthStencil {
    depth_enable: bool,
    depth_write: bool,
    depth_func: u8,
    stencil_enable: bool,
    read_mask: u8,
    write_mask: u8,
    front: Face,
    back: Face,
}

#[derive(Deserialize, PartialEq)]
struct Face {
    fail: u8,
    depth_fail: u8,
    pass: u8,
    func: u8,
}

pub fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = std::fs::read(path).map_err(|e| named(&e))?;
    serde_json::from_slice(&text).map_err(|e| named(&e))
}

/// Direct3D ignores entries after the first when targets blend alike.
fn normal(mut blend: Blend) -> Blend {
    if !blend.independent {
        blend.targets.truncate(1);
    }
    blend
}

struct Captures<'a> {
    folder: &'a Path,
    sets: HashMap<String, (HashMap<u32, State>, Vec<Layout>)>,
}

impl Captures<'_> {
    fn shader(&self, set: &str, hash: &Option<String>) -> Result<Option<ShaderId>> {
        let Some(hash) = hash else { return Ok(None) };
        let path = self.folder.join(set).join(format!("shaders/{hash}.dxbc"));
        let bytecode = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        shader_id(&bytecode).map(Some)
    }

    fn state(&mut self, set: &str, id: u32) -> Result<()> {
        if !self.sets.contains_key(set) {
            let capture: Capture = read(&self.folder.join(set).join("draw-states.json"))?;
            let states = capture.states.into_iter().map(|s| (s.id, s)).collect();
            self.sets
                .insert(set.into(), (states, capture.input_layouts));
        }
        match self.sets[set].0.contains_key(&id) {
            true => Ok(()),
            false => Err(format!("{set} has no state {id}")),
        }
    }

    /// A captured state as a pipeline, and its rasterizer and depth-stencil state. Anything the list cannot express is
    /// an error, not ignored.
    fn describe(&mut self, set: &str, id: u32) -> Result<(PipelineDesc, Option<Fixed>)> {
        self.state(set, id)?;
        let (states, layouts) = &self.sets[set];
        let s = &states[&id];
        if let Some(cs) = self.shader(set, &s.compute)? {
            return Ok((PipelineDesc::Compute(ComputeDesc { cs }), None));
        }
        if s.geometry.is_some() || s.hull.is_some() || s.domain.is_some() {
            return Err("has a geometry, hull or domain shader".into());
        }
        let bound = s.targets.iter().flatten().chain(&s.depth_target);
        if bound.into_iter().any(|t| t.samples != 1) {
            return Err("is multisampled".into());
        }
        let mut rtv_formats: Vec<u32> = s
            .targets
            .iter()
            .map(|t| t.as_ref().map_or(0, |t| t.view_format))
            .collect();
        while rtv_formats.last() == Some(&0) {
            rtv_formats.pop();
        }
        let input_layout = match s.input_layout {
            Some(i) => layouts.get(i).ok_or("no such layout")?.elements.clone(),
            None => Vec::new(),
        };
        let desc = RenderDesc {
            vs: self.shader(set, &s.vertex)?.ok_or("no vertex shader")?,
            hs: None,
            ds: None,
            ps: self.shader(set, &s.pixel)?,
            input_layout,
            topology: s.topology,
            rtv_formats,
            dsv_format: s.depth_target.as_ref().map_or(0, |t| t.view_format),
            sample_count: 1,
            sample_mask: s.sample_mask,
            blend: normal(s.blend.clone().ok_or("the default blend state")?),
            depth_output: DepthOutput::Metal,
        };
        let r = s.rasterizer.as_ref().ok_or("the default rasterizer")?;
        let usual = r.fill == 3 && r.depth_clip && r.scissor;
        if !usual || r.front_ccw || r.multisample || r.line_aa || !(1..=3).contains(&r.cull) {
            return Err("a rasterizer state no rule has".into());
        }
        let bias = [Bias::None, Bias::Shadow, Bias::Decal]
            .into_iter()
            .find(|b| b.values() == (r.depth_bias, r.slope_bias, r.depth_bias_clamp))
            .ok_or("a depth bias no rule has")?;
        let d = s.depth_stencil.as_ref().ok_or("the default depth state")?;
        if d.stencil_enable && d.front != d.back {
            return Err("two-sided stencil".into());
        }
        let fixed = Fixed {
            bias,
            depth: Depth {
                test: d.depth_enable,
                write: d.depth_write,
                compare: d.depth_func,
            },
            stencil: d.stencil_enable.then_some(Stencil {
                read: d.read_mask,
                write: d.write_mask,
                fail: d.front.fail,
                depth_fail: d.front.depth_fail,
                pass: d.front.pass,
                compare: d.front.func,
            }),
        };
        Ok((PipelineDesc::Render(Box::new(desc)), Some(fixed)))
    }

    /// The combined file must say the same as the state, in the fields it has.
    fn agrees(&self, set: &str, c: &Combination, desc: &PipelineDesc) -> Result<bool> {
        let formats = |targets: &[Option<(u32, u32)>]| -> Vec<u32> {
            targets.iter().flatten().map(|t| t.0).collect()
        };
        Ok(match desc {
            PipelineDesc::Compute(d) => self.shader(set, &c.compute)? == Some(d.cs),
            PipelineDesc::Render(d) => {
                self.shader(set, &c.vertex)? == Some(d.vs)
                    && self.shader(set, &c.pixel)? == d.ps
                    && c.layout == d.input_layout
                    && c.blend.clone().map(normal).as_ref() == Some(&d.blend)
                    && formats(&c.targets) == d.rtv_formats
                    && c.depth_target.map_or(0, |t| t.0) == d.dsv_format
            }
        })
    }
}

pub struct Report {
    pub draws: (usize, usize),
    pub computes: (usize, usize),
    pub states: usize,
    /// How many captured pipelines each rule accounts for.
    pub by_rule: BTreeMap<String, usize>,
    pub problems: Vec<String>,
}

/// What the list says about one pipeline.
pub struct Listed {
    pub rules: Vec<String>,
    pub fixed: Vec<Fixed>,
}

/// `list` is the finished file's, so this tests what later pieces will read.
pub fn against_captures(list: &HashMap<PipelineDesc, Listed>, folder: &Path) -> Result<Report> {
    let combined: Combined = read(&folder.join("pipelines.json"))?;
    let mut captures = Captures {
        folder,
        sets: HashMap::new(),
    };
    let mut report = Report {
        draws: (0, 0),
        computes: (0, 0),
        states: 0,
        by_rule: BTreeMap::new(),
        problems: Vec::new(),
    };
    for (number, c) in combined.pipelines.iter().enumerate() {
        let mut problems = Vec::new();
        let mut rules = Vec::new();
        if c.states.is_empty() {
            problems.push("has no captured state".to_string());
        }
        for (set, id) in &c.states {
            report.states += 1;
            let (desc, fixed) = match captures.describe(set, *id) {
                Ok(found) => found,
                Err(e) => {
                    problems.push(format!("{set} {id}: {e}"));
                    continue;
                }
            };
            if !captures.agrees(set, c, &desc)? {
                problems.push(format!("{set} {id}: the two capture files disagree"));
            }
            match list.get(&desc) {
                None => problems.push(format!("{set} {id}: not in the list: {desc:?}")),
                Some(listed) => {
                    if let Some(f) = fixed.filter(|f| !listed.fixed.contains(f)) {
                        problems.push(format!(
                            "{set} {id}: listed by {:?}, but not with {f:?}",
                            listed.rules
                        ));
                    }
                    rules.extend(listed.rules.iter().cloned());
                }
            }
        }
        let count = if c.compute.is_some() {
            &mut report.computes
        } else {
            &mut report.draws
        };
        count.1 += 1;
        if problems.is_empty() {
            count.0 += 1;
        }
        rules.sort();
        rules.dedup();
        for rule in rules {
            *report.by_rule.entry(rule).or_default() += 1;
        }
        report
            .problems
            .extend(problems.into_iter().map(|p| format!("#{number} {p}")));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{ALPHA, blend};

    #[test]
    fn blends_compare_by_what_direct3d_uses() {
        let one = blend(ALPHA, [15; 4], false);
        let mut eight = one.clone();
        eight.targets = vec![one.targets[0].clone(); 8];
        assert_eq!(normal(eight), one);
        let several = blend(ALPHA, [7, 15, 15, 15], false);
        assert_eq!(normal(several.clone()), several);
    }
}
