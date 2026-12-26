//! h3-import CAPTURES_DIR OUT_DIR
//!
//! Job 3's pipelines.json -> the list h3-convert reads (OUT_DIR/pipelines.json),
//! with the shaders under the DXBC checksum names it expects (OUT_DIR/dxbc).
//! Pipeline `p017` is entry 17 of the captured list. Nothing is dropped: a
//! setting that has no place in the list stops the import.
use std::{
    collections::{BTreeMap, BTreeSet},
    process::ExitCode,
};
use step0_shaders::{
    Res, capture,
    d3d11::{Manifest, Pipeline, Render},
    dxbc::Dxbc,
    read_json, sha256, write_json,
};

struct Shaders {
    dirs: Vec<String>,
    out: String,
    /// SHA-256 as captured -> DXBC checksum
    known: BTreeMap<String, String>,
}

impl Shaders {
    fn get(&mut self, sha: &str) -> Res<String> {
        if let Some(id) = self.known.get(sha) {
            return Ok(id.clone());
        }
        let mut paths = self
            .dirs
            .iter()
            .map(|d| format!("{d}/shaders/{sha}.dxbc"))
            .filter(|p| std::path::Path::new(p).exists());
        let path = paths
            .next()
            .ok_or_else(|| format!("shader {sha} is in no capture"))?;
        let raw = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        if sha256::hex(&raw) != sha {
            return Err(format!("{path}: damaged, its SHA-256 is not its name"));
        }
        let id = Dxbc::parse(&raw).map_err(|e| format!("{path}: {e}"))?.id;
        if self.known.values().any(|v| *v == id) {
            return Err(format!("{path}: two shaders share DXBC checksum {id}"));
        }
        let to = format!("{}/dxbc/{id}.dxbc", self.out);
        std::fs::write(&to, raw).map_err(|e| format!("{to}: {e}"))?;
        self.known.insert(sha.into(), id.clone());
        Ok(id)
    }
}

fn render(id: &str, p: &capture::Pipeline, shaders: &mut Shaders) -> Res<Render> {
    let need = |what: &str| format!("{id}: no {what}");
    if p.geometry.is_some() || p.hull.is_some() || p.domain.is_some() {
        return Err(format!("{id}: geometry or tessellation stage"));
    }
    // One sample count for the whole pipeline, as in D3D11.
    let bound = p.targets.iter().flatten().chain(&p.depth_target);
    let samples: BTreeSet<u32> = bound.map(|t| t.1).collect();
    if samples.len() != 1 {
        return Err(format!("{id}: sample counts {samples:?}"));
    }
    let mut formats: Vec<u32> = p.targets.iter().map(|t| t.map_or(0, |t| t.0)).collect();
    formats.truncate(formats.iter().rposition(|f| *f != 0).map_or(0, |i| i + 1));
    Ok(Render {
        id: id.into(),
        vs: shaders.get(p.vertex.as_ref().ok_or_else(|| need("vertex shader"))?)?,
        ps: p.pixel.as_ref().map(|s| shaders.get(s)).transpose()?,
        input_layout: p.layout.clone(),
        topology: match p.topology_class.as_deref() {
            Some("point") => 1,
            Some("line") => 2,
            Some("triangle") => 4,
            other => return Err(format!("{id}: topology class {other:?}")),
        },
        rtv_formats: formats,
        dsv_format: p.depth_target.map_or(0, |t| t.0),
        sample_count: samples.into_iter().next().unwrap_or(1),
        sample_mask: p.sample_mask.ok_or_else(|| need("sample mask"))?,
        blend: p.blend.clone().ok_or_else(|| need("blend state"))?,
    })
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, out] = args.as_slice() else {
        return Err("usage: h3-import CAPTURES_DIR OUT_DIR".into());
    };
    let captured: capture::Pipelines = read_json(&format!("{from}/pipelines.json"))?;
    if captured.schema != 1 {
        return Err(format!("capture schema {} is not 1", captured.schema));
    }
    std::fs::create_dir_all(format!("{out}/dxbc")).map_err(|e| format!("{out}: {e}"))?;
    let names: BTreeSet<&String> = captured
        .pipelines
        .iter()
        .flat_map(|p| p.states.iter().map(|s| &s.0))
        .collect();
    let mut shaders = Shaders {
        dirs: names.iter().map(|n| format!("{from}/{n}")).collect(),
        out: out.clone(),
        known: BTreeMap::new(),
    };
    let mut pipelines = vec![];
    for (i, p) in captured.pipelines.iter().enumerate() {
        let id = format!("p{i:03}");
        pipelines.push(match &p.compute {
            Some(cs) => Pipeline::Compute {
                id,
                cs: shaders.get(cs)?,
            },
            None => Pipeline::Render(Box::new(render(&id, p, &mut shaders)?)),
        });
    }
    let compute = captured.pipelines.iter().filter(|p| p.compute.is_some());
    println!(
        "{} draw and {} compute pipelines, {} shaders, from {} captures",
        pipelines.len() - compute.clone().count(),
        compute.count(),
        shaders.known.len(),
        names.len()
    );
    write_json(
        &format!("{out}/pipelines.json"),
        &Manifest {
            schema: 1,
            source: "job 3 captures".into(),
            pipelines,
        },
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("STOPPED: {e}");
            ExitCode::from(2)
        }
    }
}
