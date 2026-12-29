//! Lists every pipeline Halo 3 can ask for, from its map files, for hn-build to build before the first game.
//!
//! ```text
//! hn-pipelines build MAPS_FOLDER CAPTURES_FOLDER LIST.json [TEXTS_FOLDER SHADERS.pack]
//!                                                            reads the 38 maps, writes the list
//! hn-pipelines check LIST.json CAPTURES_FOLDER               compares a list with Step 0's captures
//! ```
//! Exit 0: done, and for `check` every captured pipeline is in the list. 1: a problem, named. 2: wrong arguments.
//! 3: `check` found captured pipelines the list does not have.
//!
//! `build` uses the captures for one thing: the bytes of the text shaders, which the engine compiles itself and no map
//! has. It takes every shader the original created that is in none of the 38 maps, and never looks at a captured draw.
//! Two of the four were created but never drawn, so no capture has their bytes: TEXTS_FOLDER has them as `*.dxbc`, found
//! by their SHA-256. SHADERS.pack gets the bytes of every shader in the list, for hn-build. With these two arguments a
//! text shader without bytes is an error, not a remark.
//!
//! Beside LIST.json, `build` writes `LIST.left-out.tsv`: what the rules did not list, for `checks/left-out.py`.
mod check;
mod left_out;
mod list;
mod map;
mod rules;
mod tables;
mod tags;

use hn_abi::pipeline::{PipelineDesc, ShaderId};
use left_out::LeftOut;
use list::{List, Uses};
use map::{Map, Result};
use rules::Rule;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use tables::Fixed;
use tags::{Codes, Sha256};

/// Plan 5, K5.
const CEILING: usize = 60_000;
/// 27 multiplayer, 9 missions, 2 cinematics.
const MAPS: usize = 38;
/// The engine compiles this many texts: one vertex shader, three pixel shaders.
const TEXTS: (usize, usize) = (1, 3);

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let result = match args.iter().map(PathBuf::as_path).collect::<Vec<_>>()[..] {
        [verb, maps, captures, out] if verb == Path::new("build") => {
            build(maps, captures, out, None)
        }
        [verb, maps, captures, out, texts, pack] if verb == Path::new("build") => {
            build(maps, captures, out, Some((texts, pack)))
        }
        [verb, list, captures] if verb == Path::new("check") => check(list, captures),
        _ => {
            eprintln!(
                "usage: hn-pipelines build MAPS CAPTURES LIST.json [TEXTS SHADERS.pack] | check LIST.json CAPTURES"
            );
            return ExitCode::from(2);
        }
    };
    result.unwrap_or_else(|e| {
        eprintln!("stopped: {e}");
        ExitCode::FAILURE
    })
}

/// One map's part of the work.
struct MapResult {
    list: List,
    seen: HashMap<Sha256, ShaderId>,
    code: Codes,
    tags: BTreeMap<String, usize>,
    name: String,
}

fn one_map(path: &Path, number: usize) -> Result<MapResult> {
    let map = Map::open(path)?;
    let mut list = List::default();
    let reader = rules::map_pipelines(&map, &mut list).map_err(|e| format!("{}: {e}", map.name))?;
    let (seen, code) = (reader.seen, reader.code);
    list.stamp(number);
    let mut tags = BTreeMap::new();
    for tag in map.tags.iter().flatten() {
        if rules::DRAWING.iter().any(|(k, _)| *k == &tag.kind.0) {
            *tags.entry(tag.kind.to_string()).or_default() += 1;
        }
    }
    Ok(MapResult {
        list,
        seen,
        code,
        tags,
        name: map.name,
    })
}

fn build(
    maps: &Path,
    captures: &Path,
    out: &Path,
    full: Option<(&Path, &Path)>,
) -> Result<ExitCode> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(maps)
        .map_err(|e| format!("{}: {e}", maps.display()))?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<_>>()?;
    // The two shared files hold textures and sounds for the others, and are not levels.
    paths.retain(|p| {
        p.extension().is_some_and(|e| e == "map")
            && !p
                .file_stem()
                .is_some_and(|s| s == "shared" || s == "campaign")
    });
    paths.sort();
    if paths.len() != MAPS {
        return Err(format!("{} maps, expected {MAPS}", paths.len()));
    }

    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let results = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else {
                            return done;
                        };
                        done.push((i, one_map(path, i)));
                    }
                })
            })
            .collect();
        let mut all: Vec<_> = threads
            .into_iter()
            .flat_map(|t| t.join().expect("a worker does not panic"))
            .collect();
        all.sort_by_key(|(i, _)| *i);
        all
    });

    let (mut list, mut seen) = (List::default(), HashMap::new());
    let (mut names, mut tags) = (Vec::new(), BTreeMap::<String, usize>::new());
    let mut codes = Codes::new();
    for (_, result) in results {
        let result = result?;
        println!(
            "  {:<18} {:>6} pipelines",
            result.name,
            result.list.pipelines.len()
        );
        list.merge(result.list);
        seen.extend(result.seen);
        for (id, code) in &result.code {
            tags::keep(&mut codes, *id, code)?;
        }
        names.push(result.name);
        for (kind, n) in result.tags {
            *tags.entry(kind).or_default() += n;
        }
    }
    let mut folders = captured_shaders(captures)?;
    folders.extend(full.map(|(texts, _)| texts.to_path_buf()));
    let missing = text_shaders(captures, &folders, &seen, &mut list, &mut codes)?;
    list.as_asked(&codes)?;
    if let Some((texts, pack)) = full {
        if !missing.is_empty() {
            let texts = texts.display();
            return Err(format!("not in a capture or in {texts}: {missing:?}"));
        }
        write_pack(&list, &codes, pack)?;
    }
    write(&list, &names, out)?;
    left_out::write(
        &out.with_extension("left-out.tsv"),
        &left_out(&list, &codes),
    )?;
    summary(&list, &tags, seen.len(), &missing);
    Ok(ExitCode::SUCCESS)
}

/// What the rules tried and could not list, the maps' shaders that they never asked for, and shapes with a gap.
fn left_out(list: &List, codes: &Codes) -> LeftOut {
    let mut all = LeftOut::new();
    for (why, n) in &list.skipped {
        *all.entry(format!("tried: {why}")).or_default() += n;
    }
    let used = used(list);
    let unused = codes.keys().filter(|id| !used.contains(id)).count();
    all.insert("unused: shaders of the maps".into(), unused as u64);
    left_out::bare_shapes(left_out::bound(list.pipelines.keys()), &mut all);
    all
}

/// The captures' folders of saved shaders.
fn captured_shaders(captures: &Path) -> Result<Vec<PathBuf>> {
    let mut all = files(captures)?;
    all.retain(|p| p.join("shaders.json").exists());
    Ok(all.iter().map(|p| p.join("shaders")).collect())
}

fn files(folder: &Path) -> Result<Vec<PathBuf>> {
    let named = |e: std::io::Error| format!("{}: {e}", folder.display());
    let mut all = std::fs::read_dir(folder)
        .map_err(named)?
        .map(|entry| entry.map(|e| e.path()).map_err(named))
        .collect::<Result<Vec<_>>>()?;
    all.sort();
    Ok(all)
}

/// The shader in `folders` whose SHA-256 is `hash`. A file's name is never trusted.
fn find_shader(folders: &[PathBuf], hash: &str) -> Result<Option<Vec<u8>>> {
    for folder in folders {
        let named = folder.join(format!("{hash}.dxbc"));
        let candidates = if named.exists() {
            vec![named]
        } else {
            files(folder)?
        };
        for path in candidates {
            if path.extension().is_some_and(|e| e == "dxbc") {
                let code = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                if hex(&tags::sha256(&code)) == hash {
                    return Ok(Some(code));
                }
            }
        }
    }
    Ok(None)
}

fn hex(hash: &Sha256) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// Finds the shaders the original created that no map has. Returns the names of those whose bytes were never saved.
fn text_shaders(
    captures: &Path,
    folders: &[PathBuf],
    in_maps: &HashMap<Sha256, ShaderId>,
    list: &mut List,
    codes: &mut Codes,
) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Created {
        stage: String,
    }
    let in_maps: BTreeSet<String> = in_maps.keys().map(hex).collect();
    let mut created = BTreeMap::new();
    for folder in files(captures)? {
        let shaders = folder.join("shaders.json");
        if shaders.exists() {
            let shaders: BTreeMap<String, Created> = check::read(&shaders)?;
            let new = shaders.into_iter().filter(|(h, _)| !in_maps.contains(h));
            created.extend(new.map(|(hash, shader)| (hash, shader.stage)));
        }
    }
    let count = |stage| created.values().filter(|s| *s == stage).count();
    if (count("vertex"), count("pixel")) != TEXTS || created.len() != TEXTS.0 + TEXTS.1 {
        return Err(format!(
            "the original created {} shaders that are in no map, not the {TEXTS:?} its texts make: {:?}",
            created.len(),
            created.keys()
        ));
    }
    let (mut vertex, mut pixel, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    for (hash, stage) in created {
        let Some(bytecode) = find_shader(folders, &hash)? else {
            missing.push(format!("{stage} {hash}"));
            continue;
        };
        let id = tags::shader_id(&bytecode)?;
        tags::keep(codes, id, &bytecode)?;
        if stage == "vertex" {
            &mut vertex
        } else {
            &mut pixel
        }
        .push(id);
    }
    rules::text(&vertex, &pixel, list);
    Ok(missing)
}

fn used(list: &List) -> BTreeSet<ShaderId> {
    let shaders = list.pipelines.keys().flat_map(|desc| match desc {
        PipelineDesc::Compute(c) => [Some(c.cs), None],
        PipelineDesc::Render(r) => [Some(r.vs), r.ps],
    });
    shaders.flatten().collect()
}

/// Every shader that the list uses, in the order of their names: its length in 4 bytes, then its bytes.
fn write_pack(list: &List, codes: &Codes, out: &Path) -> Result<()> {
    let used = used(list);
    let mut pack = Vec::new();
    for id in &used {
        let code = codes
            .get(id)
            .ok_or_else(|| format!("shader {id} is listed, but its bytes were not read"))?;
        let size = u32::try_from(code.len()).map_err(|e| format!("shader {id}: {e}"))?;
        pack.extend_from_slice(&size.to_le_bytes());
        pack.extend_from_slice(code);
    }
    println!("shaders packed: {}, {} bytes", used.len(), pack.len());
    replace(out, &pack)
}

/// Written beside the old file and moved into place, so a stopped run leaves no half file.
fn replace(out: &Path, bytes: &[u8]) -> Result<()> {
    let mut half = out.as_os_str().to_owned();
    half.push(".part");
    let half = PathBuf::from(half);
    std::fs::write(&half, bytes).map_err(|e| format!("{}: {e}", half.display()))?;
    std::fs::rename(&half, out).map_err(|e| format!("{}: {e}", out.display()))
}

/// One entry of the file. The description's own fields come first, so an entry reads as a `PipelineDesc`.
#[derive(Serialize)]
struct Entry<'a> {
    #[serde(flatten)]
    desc: &'a PipelineDesc,
    rules: &'a BTreeSet<Rule>,
    tags: Vec<String>,
    /// Numbers into the file's `fixed` list. Culling is chosen per object or material while playing, so any of the
    /// three goes with each.
    fixed: Vec<usize>,
    maps: u32,
}

fn write(list: &List, maps: &[String], out: &Path) -> Result<()> {
    let mut pipelines: Vec<(&PipelineDesc, &Uses)> = list.pipelines.iter().collect();
    pipelines.sort_by_key(|(desc, _)| *desc);
    let fixed: BTreeSet<Fixed> = pipelines
        .iter()
        .flat_map(|(_, u)| u.fixed.iter().copied())
        .collect();
    let numbers: HashMap<Fixed, usize> = fixed.iter().copied().zip(0..).collect();
    let mut text = Vec::new();
    let mut put = |s: &str| text.extend_from_slice(s.as_bytes());
    put("{\n\"schema\":1,\n\"maps\":");
    put(&json(&maps)?);
    put(",\n\"rules\":");
    put(&json(&BTreeMap::from(Rule::ALL))?);
    put(",\n\"fixed\":");
    put(&json(&fixed)?);
    put(",\n\"pipelines\":[\n");
    for (i, (desc, uses)) in pipelines.iter().enumerate() {
        if i > 0 {
            put(",\n");
        }
        put(&json(&Entry {
            desc,
            rules: &uses.rules,
            tags: uses.kinds.iter().map(ToString::to_string).collect(),
            fixed: uses.fixed.iter().map(|f| numbers[f]).collect(),
            maps: uses.maps.count_ones(),
        })?);
    }
    put("\n]}\n");
    replace(out, &text)
}

fn json(value: &(impl Serialize + ?Sized)) -> Result<String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn summary(list: &List, tags: &BTreeMap<String, usize>, shaders: usize, missing: &[String]) {
    let total = list.pipelines.len();
    let (mut draws, mut merged, mut used) = (0, BTreeSet::new(), BTreeSet::new());
    let (mut rules, mut kinds) = (BTreeMap::<Rule, (usize, usize)>::new(), BTreeMap::new());
    for (desc, uses) in &list.pipelines {
        if let PipelineDesc::Render(d) = desc {
            draws += 1;
            // Metal has one class for all triangles.
            let mut d = d.clone();
            d.topology = d.topology.min(tables::LIST);
            used.insert(d.vs);
            used.extend(d.ps);
            merged.insert(d);
        }
        for rule in &uses.rules {
            let n = rules.entry(*rule).or_default();
            n.0 += 1;
            n.1 += usize::from(uses.rules.len() == 1);
        }
        for kind in &uses.kinds {
            *kinds.entry(kind.to_string()).or_insert(0) += 1;
        }
    }
    println!("tags with a rule, over all maps: {tags:?}");
    println!(
        "shaders in the maps: {shaders} different; used by a listed draw: {}",
        used.len()
    );
    println!("pipelines by rule (alone in brackets):");
    for (rule, text) in Rule::ALL {
        let (n, alone) = rules.get(&rule).copied().unwrap_or_default();
        let name = serde_json::to_string(&rule).unwrap_or_default();
        println!(
            "  {:<20} {n:>6} ({alone:>6})  {text}",
            name.trim_matches('"')
        );
    }
    println!("pipelines by tag kind: {kinds:?}");
    println!("tried by a rule, but the engine cannot draw it:");
    for (why, n) in &list.skipped {
        println!("  {n:>6}  {why}");
    }
    for name in missing {
        println!(
            "MISSING: the {name} is a text shader whose bytes no capture saved (P1.6 must supply it)"
        );
    }
    println!(
        "TOTAL {total} pipelines: {draws} draw, {} compute. With strips and lists as one, as Metal has them: {}",
        total - draws,
        merged.len() + total - draws
    );
    println!(
        "K5: {total} of {CEILING}, {:.1}%",
        100.0 * total as f64 / CEILING as f64
    );
}

fn check(list: &Path, captures: &Path) -> Result<ExitCode> {
    #[derive(Deserialize)]
    struct File {
        fixed: Vec<Fixed>,
        pipelines: Vec<serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct Notes {
        rules: Vec<String>,
        fixed: Vec<usize>,
    }
    let file: File = check::read(list)?;
    let mut listed = HashMap::new();
    let total = file.pipelines.len();
    let known: HashSet<String> = Rule::ALL
        .iter()
        .filter_map(|(rule, _)| Some(serde_json::to_value(rule).ok()?.as_str()?.to_owned()))
        .collect();
    for value in file.pipelines {
        let notes = Notes::deserialize(&value).map_err(|e| e.to_string())?;
        let desc: PipelineDesc = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if notes.rules.is_empty() || !notes.rules.iter().all(|r| known.contains(r)) {
            return Err(format!("an entry without a known rule: {desc:?}"));
        }
        let fixed = notes
            .fixed
            .iter()
            .map(|&i| file.fixed.get(i).copied().ok_or("no such fixed state"))
            .collect::<std::result::Result<_, _>>()?;
        let rules = notes.rules;
        if listed
            .insert(desc, check::Listed { rules, fixed })
            .is_some()
        {
            return Err("the list has an entry twice".into());
        }
    }
    let report = check::against_captures(&listed, captures)?;
    for problem in &report.problems {
        println!("  {problem}");
    }
    let (draws, computes) = (report.draws, report.computes);
    println!(
        "captured pipelines by the rule that lists them: {:?}",
        report.by_rule
    );
    println!(
        "{} of {} captured pipelines are in the list of {total} with the same state ({} of {} draw, {} of {} compute; \
         {} captured states compared, rasterizer and depth-stencil included)",
        draws.0 + computes.0,
        draws.1 + computes.1,
        draws.0,
        draws.1,
        computes.0,
        computes.1,
        report.states,
    );
    Ok(if report.problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    })
}
