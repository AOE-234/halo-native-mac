//! What ODST and Reach draw with, from their map files. Offline only; reads the game's files and never changes them.
//!
//! ```text
//! hn-odst-reach-pipelines odst  MAPS_FOLDER TEXTS_FOLDER COMPILED_FOLDER OUT_FOLDER
//! hn-odst-reach-pipelines reach MAPS_FOLDER TEXTS_FOLDER COMPILED_FOLDER OUT_FOLDER
//! ```
//! `TEXTS_FOLDER` holds the texts the engines compile when they start, as `tools/step0-shaders/d3dcompile_audit.py` saves
//! them, and `COMPILED_FOLDER` their compiled form. Writes `pipelines.json` (every map), `starter.json` (the first map
//! played: h100, m10) and `shaders.pack` (the shaders both need), which `hn-build convert` reads, and `left-out.tsv`,
//! what the rules did not list, for `checks/left-out.py`.
//!
//! * **ODST:** Halo 3's rules with ODST's record layouts (`build.rs`) and the passes ODST adds (`odst_rules.rs`).
//! * **Reach:** its own tag records (`reach_tags.rs`), tables (`reach_tables.rs`) and rules (`reach_rules.rs`).
//!
//! There is no recording of either game, so nothing here was compared with one. What guards the lists instead: a tag
//! kind, vertex type, blend mode or numbered shader without a rule stops the program, and every compiled shader that no
//! pipeline uses is left out by a name that says where it sits.
mod coverage;
mod layouts;
#[path = "../../hn-pipelines/src/left_out.rs"]
mod left_out;
#[allow(dead_code)]
#[path = "../../hn-pipelines/src/list.rs"]
mod list;
#[allow(dead_code)]
#[path = "../../hn-pipelines/src/map.rs"]
mod map;
mod odst;
mod reach;
mod reach_rules;
mod reach_tables;
mod reach_tags;
/// Halo 3's map reader with Reach's pointers.
#[allow(dead_code)]
mod reach_map {
    include!(concat!(env!("OUT_DIR"), "/reach_map.rs"));
}
#[allow(dead_code)]
mod rules {
    include!(concat!(env!("OUT_DIR"), "/rules.rs"));
}
#[allow(dead_code)]
mod tables {
    include!(concat!(env!("OUT_DIR"), "/tables.rs"));
}
#[allow(dead_code)]
mod tags {
    include!(concat!(env!("OUT_DIR"), "/tags.rs"));
}

use hn_abi::pipeline::{PipelineDesc, ShaderId};
use list::{List, Uses};
use map::{Map, Result};
use rules::Rule;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The texts an engine compiles when it starts: stage, checksum of the text, its length.
pub struct Text {
    stage: &'static str,
    name: &'static str,
    bytes: u64,
}
const fn text(stage: &'static str, name: &'static str, bytes: u64) -> Text {
    Text { stage, name, bytes }
}

/// Read from the calls at `halo3odst.dll` 2b64ae to 2b65e9.
const ODST_TEXTS: [Text; 4] = [
    text("ps_5_0", "ps_5_0-a7f9dd8add89", 390),
    text("ps_5_0", "ps_5_0-e411c609544b", 783),
    text("ps_5_0", "ps_5_0-f66d8c76de66", 462),
    text("vs_5_0", "vs_5_0-9a7807f30985", 351),
];
/// Read from the calls at `haloreach.dll` 2755ba to 275720.
const REACH_TEXTS: [Text; 5] = [
    text("ps_5_0", "ps_5_0-a7f9dd8add89", 390),
    text("ps_5_0", "ps_5_0-6f3188ad359e", 895),
    text("ps_5_0", "ps_5_0-f66d8c76de66", 462),
    text("vs_5_0", "vs_5_0-9a7807f30985", 351),
    text("vs_5_0", "vs_5_0-eb1f2cfaaa10", 275),
];

/// One startup text and its compiled shader.
fn startup(text: &Text, texts: &Path, compiled: &Path) -> Result<(Value, ShaderId, Vec<u8>)> {
    let source = texts.join(format!("{}.hlsl", text.name));
    let size = std::fs::metadata(&source)
        .map_err(|e| format!("{}: {e}", source.display()))?
        .len();
    if size != text.bytes {
        return Err(format!("{}: {size} bytes", source.display()));
    }
    let file = compiled.join(format!("{}.dxbc", text.name));
    let code = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let id = tags::shader_id(&code)?;
    Ok((
        json!({"name": text.name, "stage": text.stage, "bytes": text.bytes, "compiled": id}),
        id,
        code,
    ))
}

/// Every level of a game, in order. The two shared files hold textures and sounds for the others.
fn maps(folder: &Path, expected: usize) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<_>>()?;
    paths.retain(|p| {
        p.extension().is_some_and(|e| e == "map")
            && !p
                .file_stem()
                .is_some_and(|s| s == "shared" || s == "campaign")
    });
    paths.sort();
    if paths.len() != expected {
        return Err(format!("{} maps, expected {expected}", paths.len()));
    }
    Ok(paths)
}

/// `work` on every map, on up to eight threads. The results are in the maps' order.
fn each_map<T: Send>(
    paths: &[PathBuf],
    work: impl Fn(&Path) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let mut all = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else {
                            return done;
                        };
                        done.push((i, work(path)));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().expect("a worker does not panic"))
            .collect::<Vec<_>>()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .collect()
}

/// The shaders a pipeline needs.
pub fn shaders_of(desc: &PipelineDesc) -> impl Iterator<Item = ShaderId> {
    match desc {
        PipelineDesc::Compute(c) => [Some(c.cs), None],
        PipelineDesc::Render(r) => [Some(r.vs), r.ps],
    }
    .into_iter()
    .flatten()
}

/// Every shader's bytes that the list needs, each behind its length: what `hn-build convert` reads.
pub fn write_pack<'a>(
    list: impl Iterator<Item = &'a PipelineDesc>,
    codes: &tags::Codes,
    path: &Path,
) -> Result<usize> {
    let used: BTreeSet<ShaderId> = list.flat_map(shaders_of).collect();
    let mut pack = Vec::new();
    for id in &used {
        let code = codes
            .get(id)
            .ok_or_else(|| format!("shader {id} is listed, but its bytes were not read"))?;
        let size = u32::try_from(code.len()).map_err(|e| format!("shader {id}: {e}"))?;
        pack.extend_from_slice(&size.to_le_bytes());
        pack.extend_from_slice(code);
    }
    replace(path, &pack)?;
    Ok(used.len())
}

/// The list in the form of `hn-pipelines`, plus the startup texts. `only`: one map's entries. Depth, stencil and bias
/// are not part of a Metal pipeline and are not in the file: only Halo 3's were compared with a recording.
fn odst_json(
    list: &List,
    maps: &[String],
    texts: &[Value],
    unused: &coverage::Unused,
    only: Option<usize>,
) -> Value {
    let mut pipelines: Vec<(_, &Uses)> = list
        .pipelines
        .iter()
        // Text pipelines belong to no map and to all of them.
        .filter(|(_, u)| only.is_none_or(|m| u.maps == 0 || u.maps >> m & 1 != 0))
        .collect();
    pipelines.sort_by_key(|(desc, _)| *desc);
    let entries: Vec<Value> = pipelines
        .iter()
        .map(|(desc, uses)| {
            let mut entry = json!(desc);
            entry["rules"] = json!(uses.rules);
            entry["tags"] = json!(
                uses.kinds
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            );
            entry["maps"] = json!(uses.maps.count_ones());
            entry
        })
        .collect();
    json!({
        "schema": 1,
        "engine": "halo3odst",
        "startup_texts": texts,
        "maps": only.map_or(maps, |m| &maps[m..=m]),
        "rules": BTreeMap::from(Rule::ALL),
        "skipped": list.skipped,
        "unused_shaders": unused.report(),
        "pipelines": entries,
    })
}

fn write(path: &Path, value: &Value) -> Result<()> {
    replace(path, &serde_json::to_vec(value).map_err(|e| e.to_string())?)
}

fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    // Written beside the old file and moved into place, so a stopped run leaves no half list.
    // `with_extension` would give shaders.pack and shaders.json one and the same half.
    let mut half = path.as_os_str().to_owned();
    half.push(".part");
    let half = PathBuf::from(half);
    std::fs::write(&half, bytes).map_err(|e| format!("{}: {e}", half.display()))?;
    std::fs::rename(&half, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The startup shaders: notes for the file, and the vertex and pixel shaders. All must have been compiled.
fn startup_shaders(
    list: &[Text],
    texts: &Path,
    compiled: &Path,
    codes: &mut tags::Codes,
) -> Result<(Vec<Value>, Vec<ShaderId>, Vec<ShaderId>)> {
    let (mut notes, mut vertex, mut pixel) = (Vec::new(), Vec::new(), Vec::new());
    for text in list {
        let (note, id, code) = startup(text, texts, compiled)?;
        tags::keep(codes, id, &code)?;
        if text.stage == "vs_5_0" {
            &mut vertex
        } else {
            &mut pixel
        }
        .push(id);
        notes.push(note);
    }
    Ok((notes, vertex, pixel))
}

fn odst(folder: &Path, texts: &Path, compiled: &Path, out: &Path) -> Result<()> {
    // Nine missions, the hub and two cinematics.
    let paths = maps(folder, 11)?;
    let results = each_map(&paths, |path| {
        let map = Map::open(path)?;
        let mut list = List::default();
        let mut reader =
            rules::map_pipelines(&map, &mut list).map_err(|e| format!("{}: {e}", map.name))?;
        let sources = coverage::odst_sources(&mut reader)?;
        Ok((list, reader.code, sources))
    })?;
    let names = names(&paths);
    let (mut all, mut codes) = (List::default(), tags::Codes::new());
    let mut sources = coverage::Sources::default();
    for (i, (mut list, code, from)) in results.into_iter().enumerate() {
        list.stamp(i);
        println!("  {:<6} {:>6} pipelines", names[i], list.pipelines.len());
        all.merge(list);
        sources.merge(from);
        for (id, code) in code {
            tags::keep(&mut codes, id, &code)?;
        }
    }
    let unused = coverage::Unused::new(&codes, &sources, all.pipelines.keys());
    let (notes, vertex, pixel) = startup_shaders(&ODST_TEXTS, texts, compiled, &mut codes)?;
    rules::text(&vertex, &pixel, &mut all);
    for (desc, uses) in std::mem::take(&mut all.pipelines) {
        let desc = layouts::as_asked(desc, &codes)?;
        all.pipelines.entry(desc).or_default().merge(uses);
    }
    let starter = names
        .iter()
        .position(|n| n == "h100")
        .ok_or("there is no h100, the first map played")?;
    let packed = write_pack(all.pipelines.keys(), &codes, &out.join("shaders.pack"))?;
    write(
        &out.join("pipelines.json"),
        &odst_json(&all, &names, &notes, &unused, None),
    )?;
    let first = odst_json(&all, &names, &notes, &unused, Some(starter));
    let mut kinds = unused.and(&all.skipped);
    left_out::bare_shapes(left_out::bound(all.pipelines.keys()), &mut kinds);
    left_out::write(&out.join("left-out.tsv"), &kinds)?;
    write(&out.join("starter.json"), &first)?;
    println!(
        "ODST: {} pipelines from {} maps, {} in h100; {} startup texts; {packed} shaders used, {} not",
        all.pipelines.len(),
        names.len(),
        first["pipelines"].as_array().map_or(0, Vec::len),
        notes.len(),
        unused.count()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [game, folder, texts, compiled, out] = &args[..] else {
        eprintln!("usage: hn-odst-reach-pipelines odst|reach MAPS TEXTS COMPILED OUT");
        return ExitCode::from(2);
    };
    let done = std::fs::create_dir_all(out)
        .map_err(|e| e.to_string())
        .and_then(|()| match game.to_str() {
            Some("odst") => odst(folder, texts, compiled, out),
            Some("reach") => reach::build(folder, texts, compiled, out),
            _ => Err("the game is odst or reach".into()),
        });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stopped: {e}");
            ExitCode::FAILURE
        }
    }
}
