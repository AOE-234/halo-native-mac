//! Offline Halo 2 tools. The draw command uses v13 map pass references and
//! DLL vertex streams. The separate conversion probes cover the SDC inventory
//! only, and never go into the game archive.
#[cfg(airconv)]
#[path = "../../hn-build/src/airconv.rs"]
mod airconv;
mod anniversary;
mod cache;
mod draw;
mod first;
mod fixed;
#[path = "../../hn-pipelines/src/left_out.rs"]
mod left_out;
mod lit;
mod live;
mod shards;
mod v13;
use hn_abi::pipeline::*;
#[cfg(airconv)]
use hn_shaders::state;
use hn_shaders::{
    Res,
    dxbc::{Dxbc, Stage},
    sha256::sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufWriter, Write},
    path::Path,
};
#[derive(Clone, Serialize, Deserialize)]
struct Named {
    name: String,
    desc: PipelineDesc,
}
#[derive(Serialize, Deserialize)]
struct List {
    schema: u32,
    source: String,
    pipelines: Vec<Named>,
}
fn read(p: &Path) -> Res<Vec<u8>> {
    fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}
fn save(p: &Path, data: &[u8]) -> Res<()> {
    fs::write(p, data).map_err(|e| format!("{}: {e}", p.display()))
}
fn json(p: &Path, data: &impl Serialize) -> Res<()> {
    save(p, &serde_json::to_vec(data).map_err(|e| e.to_string())?)
}
fn files(dir: &Path, ext: &str) -> Res<Vec<std::path::PathBuf>> {
    let mut v = vec![];
    for f in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let p = f.map_err(|e| e.to_string())?.path();
        if p.extension().is_some_and(|e| e == ext) {
            v.push(p)
        }
    }
    v.sort();
    Ok(v)
}
fn packs(game: &Path, out: &Path) -> Res<()> {
    let dir = game.join("preload/paks");
    let mut sources = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    let mut total = 0;
    for p in files(&dir, "pck")? {
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let mut data = vec![];
        let mut tail = vec![];
        let mut hits = 0;
        let bytes = cache::pack(&p, |b| {
            if name == "cache" {
                data.extend_from_slice(b)
            }
            tail.extend_from_slice(b);
            hits += tail.windows(4).filter(|s| *s == b"DXBC").count();
            tail.drain(..tail.len().saturating_sub(3));
            Ok(())
        })
        .map_err(|e| format!("{name}: {e}"))?;
        total += bytes;
        if name == "cache" {
            let csv = read(&p.with_extension("csv"))?
                .into_iter()
                .map(char::from)
                .collect::<String>();
            let mut packed = BufWriter::new(
                fs::File::create(out.join("sources.pack")).map_err(|e| e.to_string())?,
            );
            let mut at = 0;
            cache::sources(&data, &csv, |key, src| {
                sources.insert(key.to_owned(), (at, src.len(), sha256(src).to_string()));
                packed.write_all(src).map_err(|e| e.to_string())?;
                at += src.len();
                Ok(())
            })?;
            packed.flush().map_err(|e| e.to_string())?;
        }
        sizes.insert(name, (bytes, hits));
    }
    println!(
        "{} packs, {total} bytes, {} source members, DXBC marker counts {sizes:?}",
        sizes.len(),
        sources.len()
    );
    json(&out.join("packs.json"), &sizes)?;
    json(&out.join("sources.json"), &sources)?;
    if sizes.len() != 17 || total != 17_992_915_553 || sources.len() != 366 {
        return Err("pack inventory mismatch".into());
    }
    Ok(())
}
fn layout(v: &Dxbc) -> Res<Vec<InputElement>> {
    let mut offset = 0;
    let mut all = vec![];
    for p in v.inputs.iter().filter(|p| p.system_value == 0) {
        let n = 8 - p.mask.leading_zeros();
        let base = match n {
            1 => 41,
            2 => 16,
            3 => 6,
            4 => 2,
            _ => return Err("invalid mask".into()),
        };
        let format = base
            + match p.component {
                1 => 1,
                2 => 2,
                3 => 0,
                _ => return Err("unknown component".into()),
            };
        all.push(InputElement {
            semantic: p.semantic.clone(),
            index: p.index,
            format,
            slot: 0,
            offset,
            per_instance: false,
            step_rate: 0,
        });
        offset += 4 * n;
    }
    Ok(all)
}
fn probe(v: &Dxbc, p: Option<&Dxbc>) -> Res<RenderDesc> {
    let mut targets = vec![];
    if let Some(p) = p {
        for o in &p.outputs {
            if o.semantic.eq_ignore_ascii_case("sv_target") && o.index < 8 {
                let i = o.index as usize;
                if targets.len() <= i {
                    targets.resize(i + 1, 0)
                }
                targets[i] = match o.component {
                    1 => 3,
                    2 => 4,
                    _ => 28,
                };
            }
        }
    }
    Ok(RenderDesc {
        vs: v.id,
        ps: p.map(|p| p.id),
        hs: None,
        ds: None,
        input_layout: layout(v)?,
        topology: 4,
        rtv_formats: targets,
        dsv_format: 40,
        sample_count: 1,
        sample_mask: u32::MAX,
        depth_output: DepthOutput::Metal,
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
    })
}
type Blobs = BTreeMap<ShaderId, Vec<u8>>;
fn add(blobs: &mut Blobs, b: &[u8]) -> Res<ShaderId> {
    let id = ShaderId(b.get(4..20).ok_or("short DXBC")?.try_into().unwrap());
    if let Some(old) = blobs.get(&id) {
        if old != b {
            return Err(format!("collision {id}"));
        }
    } else {
        blobs.insert(id, b.to_vec());
    }
    Ok(id)
}
fn extract(game: &Path, out: &Path, text: &Path) -> Res<()> {
    let mut blobs = Blobs::new();
    let mut families = BTreeMap::new();
    let mut permutations = BTreeMap::new();
    let mut aliases = 0;
    let mut n = 0;
    for p in files(&game.join("prebuild/shaders_2_cache/prebuild"), "sdc")? {
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let mut keys = BTreeMap::new();
        let mut directory = cache::Permutations::default();
        n += cache::sdc(&read(&p)?, |k, b| {
            if b.starts_with(b"DXBC") {
                keys.insert(k, add(&mut blobs, b)?);
            } else {
                directory.record(k, b)?;
            }
            Ok(())
        })
        .map_err(|e| format!("{name}: {e}"))?;
        if !keys.is_empty() {
            let family = directory
                .resolve(&keys)
                .map_err(|e| format!("{name}: {e}"))?;
            aliases += family.choices.len();
            permutations.insert(name.clone(), family);
        }
        families.insert(name, keys);
    }
    println!(
        "{} SDC files, {n} records, {} shaders",
        families.len(),
        blobs.len()
    );
    if blobs.len() != 25661 {
        return Err("incomplete shader inventory".into());
    }
    println!("{aliases} verified permutation keys");
    json(&out.join("permutations.json"), &permutations)?;
    let (fixed, table) = fixed::build(&read(text)?)?;
    let startup = add(&mut blobs, &fixed)?;
    save(&out.join("texts.bin"), &table)?;
    json(&out.join("shader-keys.json"), &families)?;
    let mut parsed = BTreeMap::new();
    let mut special = BTreeMap::new();
    let mut pack =
        BufWriter::new(fs::File::create(out.join("shaders.pack")).map_err(|e| e.to_string())?);
    let mut counts = [0usize; 6];
    for (&id, b) in &blobs {
        match Dxbc::parse(b) {
            Ok(d) => {
                counts[(d.version >> 16) as usize] += 1;
                parsed.insert(id, d);
            }
            Err(e)
                if e == "shader stage 3 is not supported here"
                    || e == "shader stage 4 is not supported here" =>
            {
                let stage = if e.contains("stage 3") { 3 } else { 4 };
                counts[stage] += 1;
                special.insert(id, stage);
                continue;
            }
            Err(e) => return Err(format!("{id}: {e}")),
        }
        pack.write_all(&(b.len() as u32).to_le_bytes())
            .and_then(|()| pack.write_all(b))
            .map_err(|e| e.to_string())?;
    }
    pack.flush().map_err(|e| e.to_string())?;
    println!("PS VS GS HS DS CS incl fixed {counts:?}, fixed {startup}");
    json(&out.join("tessellation.json"), &special)?;
    if counts != [19727, 5812, 0, 70, 53, 0] {
        return Err("stage census mismatch".into());
    }
    let mut list = List {
        schema: 1,
        source: "Halo 2 conversion probes only. Draw state and map membership unverified.".into(),
        pipelines: vec![],
    };
    let mut starter = List {
        schema: 1,
        source: "00a_introduction startup and UI probes only".into(),
        pipelines: vec![],
    };
    let mut seen = BTreeSet::new();
    let mut missing = vec![];
    for (name, keys) in &families {
        let ids: BTreeSet<_> = keys.values().copied().collect();
        let vs: Vec<_> = ids
            .iter()
            .filter_map(|id| parsed.get(id))
            .filter(|d| d.stage == Stage::Vertex)
            .collect();
        let ps = ids
            .iter()
            .filter_map(|id| parsed.get(id))
            .filter(|d| d.stage == Stage::Pixel);
        for (v, p) in vs.iter().map(|v| (*v, None)).chain(ps.filter_map(|p| {
            let v = vs.iter().find(|v| p.reads_unwritten(v).is_empty());
            if v.is_none() {
                missing.push(p.id)
            }
            v.map(|v| (*v, Some(p)))
        })) {
            let desc = PipelineDesc::Render(Box::new(probe(v, p)?));
            if seen.insert(desc.clone()) {
                let key = format!("{name}-{}", list.pipelines.len());
                if name.ends_with("_ui") {
                    starter.pipelines.push(Named {
                        name: key.clone(),
                        desc: desc.clone(),
                    });
                }
                list.pipelines.push(Named { name: key, desc });
            }
        }
    }
    let v = parsed
        .values()
        .find(|v| v.stage == Stage::Vertex)
        .ok_or("no vs")?;
    let desc = PipelineDesc::Render(Box::new(probe(v, parsed.get(&startup))?));
    for l in [&mut list, &mut starter] {
        l.pipelines.push(Named {
            name: "fixed-yellow".into(),
            desc: desc.clone(),
        });
    }
    println!(
        "{} probes, {} starter, {} PS without compatible family VS",
        list.pipelines.len(),
        starter.pipelines.len(),
        missing.len()
    );
    json(&out.join("unpaired.json"), &missing)?;
    json(&out.join("conversion-probes.json"), &list)?;
    json(&out.join("ui-probes.json"), &starter)
}
fn run() -> Res<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(airconv)]
    if args.len() == 1 && args[0] == "worker" {
        workers::serve();
        return Ok(());
    }
    if args.len() == 5 && args[0] == "split" {
        return draw::build(
            Path::new(&args[1]),
            Path::new(&args[2]),
            Path::new(&args[3]),
            Some(Path::new(&args[4])),
        );
    }
    if args.len() == 5 && args[0] == "live" {
        return live::build(
            Path::new(&args[1]),
            Path::new(&args[2]),
            Path::new(&args[3]),
            Path::new(&args[4]),
        );
    }
    if args.len() == 3 && args[0] == "lit" {
        return lit::build(Path::new(&args[1]), Path::new(&args[2]));
    }
    if args.len() == 3 && args[0] == "lit-package" {
        return lit::package(Path::new(&args[1]), Path::new(&args[2]));
    }
    if args.len() != 4 {
        return Err(
            "extract|packs|convert|verify|draw GAME OUTPUT HLSL, split GAME OUTPUT HLSL WORK, live GAME OUTPUT BOOT WORK, lit OUTPUT DIR, lit-package DIR SOURCE, package WORK OUTPUT HLSL, or seal|check ARCHIVE OUTPUT KERNEL".into(),
        );
    }
    let (game, out, text) = (
        Path::new(&args[1]),
        Path::new(&args[2]),
        Path::new(&args[3]),
    );
    match args[0].to_str() {
        Some("draw") => draw::build(game, out, text, None),
        Some("seal" | "check") => shards::manifest(game, out, text, args[0] == "seal"),
        Some("package") => draw::package(out, game),
        Some("extract") => extract(game, out, text),
        Some("packs") => packs(game, out),
        Some("verify") => verify(out, text),
        #[cfg(airconv)]
        Some("convert") => convert(out),
        _ => Err("unknown operation or airconv not linked".into()),
    }
}
fn main() {
    hn_abi::install_fault_net();
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
#[cfg(airconv)]
#[path = "../../hn-build/src/workers.rs"]
mod workers;
#[cfg(airconv)]
fn convert(out: &Path) -> Res<()> {
    use hn_shaders::{
        bytes::Writer,
        package::write_function,
        state::{PixelVariant, Variant},
    };
    use std::sync::{Arc, Mutex};
    if let Some(e) = airconv::MISSING {
        return Err(e.into());
    }
    let b = read(&out.join("shaders.pack"))?;
    let mut r = hn_shaders::bytes::Reader::new(&b);
    let mut jobs = vec![];
    while r.end().is_err() {
        let blob = r.bytes()?;
        let d = Dxbc::parse(blob)?;
        let variant = match d.stage {
            Stage::Compute => Variant::Compute,
            Stage::Vertex => Variant::Vertex(state::elements(&probe(&d, None)?, &d)?),
            Stage::Pixel => Variant::Pixel(PixelVariant {
                sample_mask: u32::MAX,
                dual_source: false,
                no_depth: false,
                unorm8: 0,
            }),
        };
        jobs.push(workers::Job {
            name: format!("h2_{}", d.id),
            code: Arc::new(blob.to_vec()),
            variant,
        });
    }
    drop(b);
    let libs = Mutex::new(BTreeMap::new());
    let bad = workers::convert_all(&jobs, &|f| {
        if !f.library.starts_with(b"MTLB") {
            return Err("missing MTLB".into());
        }
        let mut w = Writer::default();
        write_function(&mut w, &f);
        libs.lock().unwrap().insert(f.shader, w.0);
        Ok(())
    })?;
    let made = libs.into_inner().unwrap();
    println!(
        "airconv {}/{} libraries, {} failures",
        made.len(),
        jobs.len(),
        bad.len()
    );
    json(&out.join("airconv-errors.json"), &bad)?;
    if !bad.is_empty() || made.len() != 25539 {
        return Err("incomplete conversion".into());
    }
    let mut pack =
        BufWriter::new(fs::File::create(out.join("airconv.pack")).map_err(|e| e.to_string())?);
    for bytes in made.values() {
        pack.write_all(bytes).map_err(|e| e.to_string())?;
    }
    pack.flush().map_err(|e| e.to_string())
}

fn verify(out: &Path, text: &Path) -> Res<()> {
    use hn_shaders::{
        bytes::Reader,
        package::read_function,
        texts::{Request, TextShaders},
    };
    let fixed = TextShaders::read(&read(&out.join("texts.bin"))?)?;
    let source = read(text)?;
    let id = Dxbc::parse(
        fixed
            .find(&Request::plain(&source, "ps_5_0"))
            .ok_or("missing fixed text")?,
    )?
    .id;
    let mut converted = BTreeSet::new();
    {
        let pack = read(&out.join("airconv.pack"))?;
        let mut r = Reader::new(&pack);
        while r.end().is_err() {
            let f = read_function(&mut r)?;
            if !f.library.starts_with(b"MTLB") || !converted.insert(f.shader) {
                return Err(format!("bad or repeated library {}", f.shader));
            }
        }
    }
    let mut shaders = BTreeSet::new();
    {
        let pack = read(&out.join("shaders.pack"))?;
        let mut r = Reader::new(&pack);
        while r.end().is_err() {
            shaders.insert(Dxbc::parse(r.bytes()?)?.id);
        }
    }
    if shaders != converted || converted.len() != 25539 || !converted.contains(&id) {
        return Err("shader coverage mismatch".into());
    }
    let mut all = BTreeSet::new();
    for file in ["conversion-probes.json", "ui-probes.json"] {
        let list: List =
            serde_json::from_slice(&read(&out.join(file))?).map_err(|e| e.to_string())?;
        let mut used = BTreeSet::new();
        for named in &list.pipelines {
            if file == "ui-probes.json" && !all.contains(&named.desc) {
                return Err(format!("{} absent from full probe list", named.name));
            }
            match &named.desc {
                PipelineDesc::Render(r) => {
                    hn_shaders::state::check(r)?;
                    used.insert(r.vs);
                    used.extend(r.ps);
                }
                PipelineDesc::Compute(c) => {
                    used.insert(c.cs);
                }
            }
            if file == "conversion-probes.json" {
                all.insert(named.desc.clone());
            }
        }
        if list.schema != 1
            || !used.contains(&id)
            || !used.is_subset(&converted)
            || (file == "conversion-probes.json" && used != converted)
        {
            return Err(format!("{file}: incomplete probe coverage"));
        }
        println!(
            "{file}: {} conversion probes, {} shader IDs verified",
            list.pipelines.len(),
            used.len()
        );
    }
    Ok(())
}
