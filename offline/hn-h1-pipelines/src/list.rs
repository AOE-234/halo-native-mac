use super::*;
use hn_abi::pipeline::*;
use hn_shaders::{dxbc::Stage, state};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct List {
    pub schema: u32,
    pub source: String,
    pub pipelines: Vec<Named>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub desc: PipelineDesc,
}
pub fn render(v: &Dxbc, p: Option<&Dxbc>) -> Result<PipelineDesc> {
    let input_layout = v
        .inputs
        .iter()
        .filter(|i| i.system_value == 0)
        .map(|i| {
            let format = match i.mask.count_ones() {
                1 => 41,
                2 => 16,
                3 => 6,
                _ => 2,
            } + match i.component {
                1 => 1,
                2 => 2,
                _ => 0,
            };
            InputElement {
                semantic: i.semantic.clone(),
                index: i.index,
                format,
                slot: 0,
                offset: u32::MAX,
                per_instance: false,
                step_rate: 0,
            }
        })
        .collect();
    let mut rtv_formats = vec![];
    if let Some(p) = p {
        for out in &p.outputs {
            if out.semantic.eq_ignore_ascii_case("SV_TARGET") && out.index < 8 {
                rtv_formats.resize(rtv_formats.len().max(out.index as usize + 1), 0);
                rtv_formats[out.index as usize] = match out.component {
                    1 => 3,
                    2 => 4,
                    _ => 28,
                };
            }
        }
    }
    let r = RenderDesc {
        vs: v.id,
        hs: None,
        ds: None,
        ps: p.map(|s| s.id),
        input_layout,
        topology: 4,
        rtv_formats,
        dsv_format: 45,
        sample_count: 1,
        sample_mask: u32::MAX,
        blend: Blend {
            alpha_to_coverage: false,
            independent: false,
            targets: vec![BlendTarget {
                enable: false,
                src: 2,
                dst: 1,
                op: 1,
                src_alpha: 2,
                dst_alpha: 1,
                op_alpha: 1,
                write_mask: 15,
            }],
        },
        depth_output: DepthOutput::Metal,
    };
    state::check(&r)?;
    Ok(PipelineDesc::Render(Box::new(r)))
}
pub fn feeds(v: &Dxbc, p: &Dxbc) -> bool {
    p.inputs
        .iter()
        .filter(|i| i.used != 0 && !matches!(i.system_value, 6..=10))
        .all(|i| {
            v.outputs.iter().any(|o| {
                o.register == i.register
                    && i.used & !o.mask == 0
                    && i.index == o.index
                    && i.component == o.component
                    && i.semantic.eq_ignore_ascii_case(&o.semantic)
            })
        })
}
pub fn make(pack: &Pack, ids: &BTreeSet<ShaderId>, label: &str) -> Result<List> {
    let mut pipelines = vec![];
    let mut vs = vec![];
    let mut ps = vec![];
    for id in ids {
        let code = Dxbc::parse(pack.get(id).ok_or("shader missing")?)?;
        match code.stage {
            Stage::Vertex => vs.push(code),
            Stage::Pixel => ps.push(code),
            Stage::Compute => pipelines.push(Named {
                name: format!("cs-{id}"),
                desc: PipelineDesc::Compute(ComputeDesc { cs: *id }),
            }),
        }
    }
    let mut visited = BTreeSet::new();
    for p in &ps {
        let v = vs
            .iter()
            .find(|v| feeds(v, p))
            .or_else(|| {
                vs.iter()
                    .find(|v| p.reads_unwritten(v).is_empty())
                    .inspect(|_| eprintln!("register-only validation for {}", p.id))
            })
            .ok_or_else(|| format!("{label}: no vertex shader feeds {}", p.id))?;
        visited.insert(v.id);
        pipelines.push(Named {
            name: format!("ps-{}", p.id),
            desc: render(v, Some(p))?,
        });
    }
    for v in &vs {
        if !visited.contains(&v.id) {
            pipelines.push(Named {
                name: format!("vs-{}", v.id),
                desc: render(v, None)?,
            });
        }
    }
    println!(
        "{label}: {} vertex, {} pixel, {} pipelines",
        vs.len(),
        ps.len(),
        pipelines.len()
    );
    Ok(List {
        schema: 1,
        source: format!("{label}. Signature coverage only. Draw states unverified."),
        pipelines,
    })
}

/// Compare freshly extracted CE descriptions, not just the names. The classic list
/// picks from fewer vertex shaders than the full validation list.
pub fn audit(
    full: &List,
    starter: &List,
    archive: &Path,
    texts: &hn_shaders::texts::TextShaders,
) -> Result<()> {
    use hn_shaders::{package::Package, texts::TextShaders};
    use std::collections::HashSet;
    let package = Package::read(&fs::read(archive.join("starter.package"))?)?;
    hn_metal::archive::Confirmed::new(
        archive,
        &package,
        &hn_metal::stamp::os_build()?,
        "h1-starter",
    )?;
    if fs::read(archive.join("list.json"))? != serde_json::to_vec(&combined(full, starter)?)? {
        return Err("CE archive manifest differs".into());
    }
    let table = TextShaders::read(&fs::read(archive.join("texts.bin"))?)?;
    let desc: HashSet<_> = package.entries.iter().map(|e| &e.desc).collect();
    let ids: BTreeSet<_> = package.functions.iter().map(|f| f.shader).collect();
    if (
        full.pipelines.len(),
        starter.pipelines.len(),
        desc.len(),
        package.names(),
        ids.len(),
        table.len(),
    ) != (8745, 368, 379, 379, 373, 9)
        || combined(full, starter)?
            .pipelines
            .iter()
            .any(|p| !desc.contains(&state::canonical(&p.desc)))
        || table.write() != texts.write()
    {
        return Err("starter archive inputs differ from CE data".into());
    }
    for text in table.shaders() {
        if !ids.contains(&Dxbc::parse(text)?.id) {
            return Err("missing CE fixed text shader".into());
        }
    }
    let mut pairs = 0;
    let mut targets = BTreeSet::new();
    let mut depths = BTreeSet::new();
    let mut blended = 0;
    let mut all = HashSet::new();
    for p in &full.pipelines {
        all.insert(state::canonical(&p.desc));
        if let PipelineDesc::Render(r) = &p.desc {
            pairs += usize::from(r.ps.is_some());
            targets.insert(r.rtv_formats.clone());
            depths.insert(r.dsv_format);
            blended += usize::from(r.blend.targets.iter().any(|t| t.enable));
        }
    }
    println!(
        "Track 2-2 signature regression: {} signature pairs, {} vertex-only, {blended} blended, depth formats {depths:?}, {} target layouts. No observed draw states.",
        pairs,
        full.pipelines.len() - pairs,
        targets.len()
    );
    println!(
        "{} full descriptions plus 11 classic alternatives, including 9 fixed texts",
        desc.iter().filter(|d| all.contains(**d)).count()
    );
    Ok(())
}

/// Retain both versions where the names agree but the actual descriptor
/// changes. Subsetting by name alone silently loses eleven classic pairs.
pub fn combined(full: &List, starter: &List) -> Result<List> {
    let by_name: BTreeMap<_, _> = full.pipelines.iter().map(|p| (&p.name, p)).collect();
    let mut pipelines = Vec::new();
    for p in &starter.pipelines {
        let from_full = by_name.get(&p.name).ok_or("missing full rule")?;
        pipelines.push(Named {
            name: p.name.clone(),
            desc: from_full.desc.clone(),
        });
        if p.desc != from_full.desc {
            pipelines.push(Named {
                name: format!("classic-{}", p.name),
                desc: p.desc.clone(),
            });
        }
    }
    if pipelines.len() != 379 {
        return Err("CE pairing inventory changed".into());
    }
    Ok(List {
        schema: 1,
        source: "CE validation: full rules for starter names plus classic alternate pairs".into(),
        pipelines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::{package::Package, texts::TextShaders};
    #[test]
    #[ignore = "needs HN_CE_OUTPUT, the package made by H1.zsh"]
    fn saved_package() -> Result<()> {
        let root = std::env::var_os("HN_CE_OUTPUT").ok_or("HN_CE_OUTPUT is not set")?;
        let root = Path::new(&root);
        let load = |name: &str| fs::read(root.join(name));
        let package = Package::read(&load("ce.package")?)?;
        let metal = root.join("metal");
        if metal.is_dir() {
            for f in &package.functions {
                assert_eq!(
                    fs::read(metal.join(format!("{}.metallib", f.name)))?,
                    f.library,
                    "{}",
                    f.name
                );
            }
        }
        let full: List = serde_json::from_slice(&load("signatures.json")?)?;
        let starter: List = serde_json::from_slice(&load("starter.json")?)?;
        let maps: BTreeMap<String, BTreeSet<ShaderId>> =
            serde_json::from_slice(&load("maps.json")?)?;
        assert_eq!((full.schema, starter.schema, maps.len()), (1, 1, 30));
        let names: BTreeMap<_, _> = package
            .entries
            .iter()
            .flat_map(|e| e.names.iter().map(|n| (n, &e.desc)))
            .collect();
        assert_eq!(names.len(), full.pipelines.len());
        for p in &full.pipelines {
            assert_eq!(
                names.get(&p.name).copied(),
                Some(&state::canonical(&p.desc))
            );
        }
        let ids = |list: &List| {
            list.pipelines
                .iter()
                .flat_map(|p| match &p.desc {
                    PipelineDesc::Render(r) => [Some(r.vs), r.ps],
                    PipelineDesc::Compute(c) => [Some(c.cs), None],
                })
                .flatten()
                .collect::<BTreeSet<_>>()
        };
        let every = ids(&full);
        let first = ids(&starter);
        assert_eq!(every.len(), 8784);
        assert_eq!(first.len(), 372);
        assert!(first.is_subset(&every) && maps["bloodgulch.map"].is_subset(&first));
        assert_eq!(every, package.functions.iter().map(|f| f.shader).collect());
        let texts = TextShaders::read(&load("texts.bin")?)?;
        assert_eq!(texts.len(), 9);
        for text in texts.shaders() {
            assert!(first.contains(&Dxbc::parse(text)?.id));
        }
        let raw = load("shaders.pack")?;
        let mut reader = Reader::new(&raw);
        let mut packed = BTreeSet::new();
        while reader.end().is_err() {
            assert!(packed.insert(Dxbc::parse(reader.bytes()?)?.id));
        }
        assert_eq!(packed, every);
        println!(
            "{} Metal functions, {} pipeline descriptions, {} classic starter descriptions",
            package.functions.len(),
            names.len(),
            starter.pipelines.len()
        );
        Ok(())
    }
}
