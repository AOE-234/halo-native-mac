//! Step 0's recordings (`referee/draw-states.schema.md`) in the pipeline list's format. Entry 17 is called `p017`.
//! Nothing is dropped: a setting that has no place in the list stops the import.
use crate::list::{Named, PipelineList, Shaders, read, read_json, write_json};
use hn_abi::pipeline::{
    Blend, ComputeDesc, DepthOutput, InputElement, PipelineDesc, RenderDesc, ShaderId,
};
use hn_shaders::{Res, sha256::sha256};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Captured {
    schema: u32,
    pipelines: Vec<Pipeline>,
}

#[derive(Deserialize)]
struct Pipeline {
    compute: Option<String>,
    vertex: Option<String>,
    pixel: Option<String>,
    geometry: Option<String>,
    hull: Option<String>,
    domain: Option<String>,
    topology_class: Option<String>,
    #[serde(default)]
    layout: Vec<InputElement>,
    blend: Option<Blend>,
    sample_mask: Option<u32>,
    /// Format and sample count.
    #[serde(default)]
    targets: Vec<Option<(u32, u32)>>,
    depth_target: Option<(u32, u32)>,
    /// (capture, state id)
    states: Vec<(String, u32)>,
}

struct Found {
    folders: Vec<PathBuf>,
    shaders: Shaders,
    /// SHA-256 as recorded -> the checksum inside the shader
    known: BTreeMap<String, ShaderId>,
}

impl Found {
    fn get(&mut self, sha: &str) -> Res<ShaderId> {
        if let Some(id) = self.known.get(sha) {
            return Ok(*id);
        }
        let mut paths = self.folders.iter().map(|d| d.join(format!("{sha}.dxbc")));
        let path = paths
            .find(|p| p.exists())
            .ok_or_else(|| format!("shader {sha} is in no capture"))?;
        let raw = read(&path)?;
        if sha256(&raw).to_string() != sha {
            return Err(format!(
                "{}: damaged, its SHA-256 is not its name",
                path.display()
            ));
        }
        let id = self.shaders.add(&raw)?;
        self.known.insert(sha.into(), id);
        Ok(id)
    }
}

fn render(p: &Pipeline, found: &mut Found) -> Res<RenderDesc> {
    if p.geometry.is_some() {
        return Err("a geometry shader".into());
    }
    let bound = p.targets.iter().flatten().chain(&p.depth_target);
    let samples: BTreeSet<u32> = bound.map(|t| t.1).collect();
    let [samples] = samples.into_iter().collect::<Vec<_>>()[..] else {
        return Err("targets with different sample counts".into());
    };
    let mut optional = |s: &Option<String>| s.as_ref().map(|s| found.get(s)).transpose();
    Ok(RenderDesc {
        vs: optional(&p.vertex)?.ok_or("no vertex shader")?,
        hs: optional(&p.hull)?,
        ds: optional(&p.domain)?,
        ps: optional(&p.pixel)?,
        input_layout: p.layout.clone(),
        topology: match p.topology_class.as_deref() {
            Some("point") => 1,
            Some("line") => 2,
            Some("triangle") => 4,
            other => return Err(format!("topology class {other:?}")),
        },
        rtv_formats: p.targets.iter().map(|t| t.map_or(0, |t| t.0)).collect(),
        dsv_format: p.depth_target.map_or(0, |t| t.0),
        sample_count: samples,
        sample_mask: p.sample_mask.ok_or("no sample mask")?,
        blend: p.blend.clone().ok_or("no blend state")?,
        depth_output: DepthOutput::Metal,
    })
}

pub fn run(args: &[String]) -> Res<()> {
    let [from, list, pack] = args else {
        return Err("captures CAPTURES_DIR LIST.json SHADERS.pack".into());
    };
    let from = Path::new(from);
    let captured: Captured = read_json(&from.join("pipelines.json"))?;
    if captured.schema != 1 {
        return Err(format!("capture schema {} is not 1", captured.schema));
    }
    let names: BTreeSet<&String> = captured
        .pipelines
        .iter()
        .flat_map(|p| p.states.iter().map(|s| &s.0))
        .collect();
    let mut found = Found {
        folders: names.iter().map(|n| from.join(n).join("shaders")).collect(),
        shaders: Shaders::default(),
        known: BTreeMap::new(),
    };
    let one = |(i, p): (usize, &Pipeline)| {
        let name = format!("p{i:03}");
        let desc = match &p.compute {
            Some(cs) => found
                .get(cs)
                .map(|cs| PipelineDesc::Compute(ComputeDesc { cs })),
            None => render(p, &mut found).map(|r| PipelineDesc::Render(Box::new(r))),
        };
        desc.map_err(|e| format!("{name}: {e}")).map(|desc| Named {
            name: name.clone(),
            desc,
        })
    };
    let pipelines = captured
        .pipelines
        .iter()
        .enumerate()
        .map(one)
        .collect::<Res<Vec<_>>>()?;
    let compute = pipelines
        .iter()
        .filter(|p| matches!(p.desc, PipelineDesc::Compute(_)))
        .count();
    let draw = pipelines.len() - compute;
    println!(
        "{draw} draw and {compute} compute pipelines, {} shaders, from {} captures",
        found.known.len(),
        names.len()
    );
    found.shaders.write_pack(Path::new(pack))?;
    write_json(
        Path::new(list),
        &PipelineList {
            schema: 1,
            source: "Step 0 captures".into(),
            pipelines,
        },
    )
}
