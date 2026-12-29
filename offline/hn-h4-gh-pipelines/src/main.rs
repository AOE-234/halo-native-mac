//! Lists every pipeline that Halo 4 or Groundhog (Halo 2 Anniversary multiplayer) can ask for, from its map files.
//!
//! ```text
//! hn-h4-gh-pipelines halo4|groundhog COLLECTION_FOLDER COMPILED_TEXTS OUT_FOLDER
//! ```
//! `COMPILED_TEXTS` holds the five shaders that the engine compiles from its own texts, compiled once
//! (`build/odst-reach/compiled`; Reach's texts are the same). Writes into `OUT_FOLDER`: `pipelines.json` (all maps) and `starter.json` (the map of the crate's starting match), in
//! the form of `hn-pipelines`' list with three additions: `shaders`, `texts` and `not_listed`; and beside each the
//! shaders it uses, `pipelines.pack` and `starter.pack`, as `hn-build convert` takes them; and `left-out.tsv`, what the
//! rules did not list, for `checks/left-out.py`. Exit 0: done. 1: a problem,
//! named. 2: wrong arguments. The game's files are only read.
//!
//! What draws, and how, is in `rules`; what the lists leave out is in each file's `not_listed`.
mod blend;
mod dxbc;
mod engine;
#[path = "../../hn-pipelines/src/left_out.rs"]
mod left_out;
mod map;
mod rules;
mod tags;

use dxbc::Stage;
use engine::Engine;
use hn_abi::pipeline::{ComputeDesc, PipelineDesc, ShaderId};
use hn_shaders::{dxbc::Dxbc, state};
use left_out::LeftOut;
use rules::{Draw, Rule, Uses};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

type Result<T> = std::result::Result<T, String>;

const NOT_LISTED: [&str; 1] = [
    "pairs whose pixel shader reads data from the register of the position (rasg 8, entry 27 of some materials): Direct3D \
does not define what they draw, and Metal refuses them",
];

/// The files of the compiled texts: letters, a picture as it is, one that has only its brightness, and the two for films.
const COMPILED: [&str; 5] = [
    "vs_5_0-9a7807f30985.dxbc",
    "ps_5_0-a7f9dd8add89.dxbc",
    "ps_5_0-f66d8c76de66.dxbc",
    "vs_5_0-eb1f2cfaaa10.dxbc",
    "ps_5_0-6f3188ad359e.dxbc",
];

struct Game {
    folder: &'static str,
    starter: &'static str,
    /// Address of the engine's table of vertex layouts.
    layouts: usize,
    /// Has a campaign with films. See `rules::MENU_AFTER_SCENE`.
    films: bool,
    /// Surfaces that a rule names and this game does not have. Any other missing one is a mistake in a rule.
    without: &'static [&'static str],
}
const GAMES: [Game; 2] = [
    Game {
        folder: "halo4",
        starter: "wraparound.map",
        layouts: 0xd6_0590,
        films: true,
        without: &[],
    },
    Game {
        folder: "groundhog",
        starter: "ca_lockout.map",
        layouts: 0xd6_2d40,
        films: false,
        without: &[
            "aux_water_interaction_height",
            "aux_water_interaction_slope",
        ],
    },
];

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [game, collection, compiled, out] = &args[..] else {
        return usage();
    };
    let Some(game) = GAMES.iter().find(|g| OsStr::new(g.folder) == game) else {
        return usage();
    };
    match run(
        game,
        Path::new(collection),
        Path::new(compiled),
        Path::new(out),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stopped: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: hn-h4-gh-pipelines halo4|groundhog COLLECTION_FOLDER COMPILED_TEXTS OUT_FOLDER"
    );
    ExitCode::from(2)
}

/// Runs `work` on the file's bytes, which the Mac brings in as they are read.
fn mapped<R>(path: &Path, work: impl FnOnce(&[u8]) -> R) -> Result<R> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let length = file.metadata().map_err(|e| e.to_string())?.len() as usize;
    if length == 0 {
        return Ok(work(&[]));
    }
    // SAFETY: asks for a new view and touches no memory of ours.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            length,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if at == libc::MAP_FAILED {
        return Err(format!("{}: cannot be mapped", path.display()));
    }
    let view = View { at, length };
    // SAFETY: a private, read-only view of a whole file that nothing changes while we read it.
    Ok(work(unsafe {
        std::slice::from_raw_parts(view.at.cast(), view.length)
    }))
}

/// A mapped file, given back however the work with it ends.
struct View {
    at: *mut libc::c_void,
    length: usize,
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: made by `mapped` with this length; nothing keeps a part of it.
        unsafe { libc::munmap(self.at, self.length) };
    }
}

#[derive(Clone)]
struct Found {
    stage: Stage,
    bytes: usize,
    /// A checksum of the whole shader, to see two that share a name.
    sum: u64,
    at: usize,
}

struct OneMap {
    name: String,
    path: PathBuf,
    shaders: BTreeMap<ShaderId, Found>,
    broken: usize,
    draws: rules::List,
    /// Where each shader sits.
    seats: BTreeMap<ShaderId, BTreeSet<tags::Seat>>,
    has_tags: bool,
}

fn sum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

fn one_map(path: &Path, engine: &Engine, films: bool) -> Result<OneMap> {
    let name = path
        .file_name()
        .ok_or("no file name")?
        .to_string_lossy()
        .into_owned();
    mapped(path, |data| {
        // The container of the maps: the same header as Halo 3's, version 13.
        if !data.starts_with(b"daeh") || data.get(4..8) != Some(&13u32.to_le_bytes()) {
            return Err(format!("{name}: not a map of version 13"));
        }
        let (all, broken) = dxbc::all(data);
        let mut shaders = BTreeMap::new();
        for s in all {
            let found = Found {
                stage: s.stage,
                bytes: s.bytes.len(),
                sum: sum(s.bytes),
                at: s.at,
            };
            let first = shaders.entry(s.id).or_insert_with(|| found.clone());
            if (first.stage, first.sum) != (found.stage, found.sum) {
                return Err(format!("{name}: two different shaders are named {}", s.id));
            }
        }
        let named = |e| format!("{name}: {e}");
        let reader = map::Map::read(data)
            .map_err(named)?
            .map(tags::Reader::new)
            .transpose()
            .map_err(named)?;
        if let Some(s) = shaders
            .values()
            .find(|s| !matches!(s.stage, Stage::Vertex | Stage::Pixel | Stage::Compute))
        {
            return Err(format!(
                "{name}: a shader of a stage that has no rule: {:?}",
                s.stage
            ));
        }
        let draws = reader
            .as_ref()
            .map(|r| rules::draws(r, engine, films))
            .transpose()
            .map_err(named)?
            .unwrap_or_default();
        for id in draws
            .draws
            .keys()
            .flat_map(|d| [Some(d.vs), d.ps])
            .flatten()
        {
            if !shaders.contains_key(&id) {
                return Err(format!("{name}: shader {id} is listed but not in the file"));
            }
        }
        let seats = reader.as_ref().map(tags::Reader::places);
        let seats = seats.transpose().map_err(named)?.unwrap_or_default();
        let has_tags = reader.is_some();
        Ok(OneMap {
            name: name.clone(),
            path: path.into(),
            shaders,
            broken,
            draws,
            seats,
            has_tags,
        })
    })?
}

/// The compiled texts in the form of maps, one file each; the last one also has the draws with all five.
fn compiled_texts(folder: &Path, engine: &Engine) -> Result<Vec<OneMap>> {
    let mut files = vec![];
    for name in COMPILED {
        let path = folder.join(name);
        files.push((
            name,
            std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
            path,
        ));
    }
    let mut read = files.iter().map(|(name, bytes, _)| {
        let mut one = dxbc::all(bytes).0;
        match one.pop() {
            Some(s) if one.is_empty() && s.at == 0 && s.bytes.len() == bytes.len() => Ok(s),
            _ => Err(format!("{name} is not one compiled shader")),
        }
    });
    let mut next = || {
        read.next()
            .unwrap_or_else(|| Err("a compiled text is missing".into()))
    };
    let shaders = [next()?, next()?, next()?, next()?, next()?];
    let parse = |i: usize| hn_shaders::dxbc::Dxbc::parse(&files[i].1);
    let texts = rules::Texts {
        letters: parse(0)?,
        pictures: [parse(1)?, parse(2)?],
        film_vertex: parse(3)?,
        film: parse(4)?,
    };
    let mut draws = Some(rules::texts(&texts, engine)?);
    let maps = shaders
        .iter()
        .zip(&files)
        .map(|(s, (name, _, path))| OneMap {
            name: (*name).into(),
            path: path.clone(),
            shaders: BTreeMap::from([(
                s.id,
                Found {
                    stage: s.stage,
                    bytes: s.bytes.len(),
                    sum: sum(s.bytes),
                    at: 0,
                },
            )]),
            broken: 0,
            draws: draws.take().unwrap_or_default(),
            seats: BTreeMap::new(),
            has_tags: false,
        });
    Ok(maps.collect())
}

/// The shader texts the engine compiles itself, out of its file: every text that has a `main` and Direct3D's marks.
fn texts(dll: &[u8]) -> Vec<Text> {
    dll.split(|&b| !(b == b'\t' || b == b'\n' || b == b'\r' || (0x20..0x7f).contains(&b)))
        .filter(|t| {
            t.len() > 80
                && contains(t, b"main(")
                && (contains(t, b"SV_") || contains(t, b"register("))
        })
        .map(|t| Text {
            // A vertex shader takes the vertex in; the others take what it gave out.
            stage: if contains(t, b"struct VSInput") {
                Stage::Vertex
            } else {
                Stage::Pixel
            },
            source: String::from_utf8_lossy(t).into_owned(),
        })
        .collect()
}
fn contains(text: &[u8], part: &[u8]) -> bool {
    text.windows(part.len()).any(|w| w == part)
}

#[derive(Serialize)]
struct Text {
    stage: Stage,
    source: String,
}

/// One entry of the file. The description's own fields come first, so an entry reads as a `PipelineDesc`.
#[derive(Serialize)]
struct Entry {
    #[serde(flatten)]
    desc: PipelineDesc,
    rules: BTreeSet<Rule>,
    tags: BTreeSet<String>,
    fixed: [usize; 0],
    maps: usize,
}

#[derive(Serialize)]
struct ShaderEntry {
    id: ShaderId,
    stage: Stage,
    bytes: usize,
    maps: usize,
    /// One place that holds it.
    map: String,
    at: usize,
}

/// What some of the maps ask for together.
struct Whole<'a> {
    maps: Vec<&'a OneMap>,
    shaders: BTreeMap<ShaderId, ShaderEntry>,
    /// With one bit for each map.
    draws: HashMap<Draw, (Uses, u128)>,
}

fn join<'a>(maps: Vec<&'a OneMap>) -> Whole<'a> {
    let mut shaders: BTreeMap<ShaderId, ShaderEntry> = BTreeMap::new();
    let mut draws: HashMap<Draw, (Uses, u128)> = HashMap::new();
    assert!(maps.len() <= 128, "one bit for each map");
    for (number, map) in maps.iter().enumerate() {
        for (&id, f) in &map.shaders {
            shaders
                .entry(id)
                .and_modify(|e| e.maps += 1)
                .or_insert_with(|| ShaderEntry {
                    id,
                    stage: f.stage,
                    bytes: f.bytes,
                    maps: 1,
                    map: map.name.clone(),
                    at: f.at,
                });
        }
        for (draw, uses) in &map.draws.draws {
            let all = draws.entry(*draw).or_default();
            all.0.extend(uses.iter().copied());
            all.1 |= 1 << number;
        }
    }
    Whole {
        maps,
        shaders,
        draws,
    }
}

impl Whole<'_> {
    fn computes(&self) -> impl Iterator<Item = &ShaderEntry> {
        self.shaders.values().filter(|s| s.stage == Stage::Compute)
    }

    /// The draws in order, as the graphics layer asks for them. Two that differ only in what the shader does not read are
    /// one here.
    fn asked(&self, engine: &Engine, codes: &Codes) -> Result<Vec<(PipelineDesc, (Uses, u128))>> {
        let mut draws: Vec<_> = self.draws.iter().collect();
        draws.sort_unstable_by_key(|(draw, _)| **draw);
        let mut asked: Vec<(PipelineDesc, (Uses, u128))> = Vec::with_capacity(draws.len());
        let mut places = HashMap::new();
        for (draw, (uses, maps)) in draws {
            let mut desc = draw.desc(engine)?;
            let vs = Dxbc::parse(code(codes, draw.vs)?)?;
            state::as_asked(&mut desc.input_layout, &vs)?;
            let desc = PipelineDesc::Render(Box::new(desc));
            let place = *places.entry(desc.clone()).or_insert(asked.len());
            if place == asked.len() {
                asked.push((desc, Default::default()));
            }
            let all = &mut asked[place].1;
            all.0.extend(uses);
            all.1 |= maps;
        }
        Ok(asked)
    }

    /// Entry by entry, because the list of all maps is too long to build in memory first.
    fn write(&self, engine: &Engine, texts: &[Text], codes: &Codes, out: &Path) -> Result<()> {
        let draws = self.asked(engine, codes)?;
        replace(out, |to| {
            let names: Vec<&str> = self
                .maps
                .iter()
                .map(|m| m.name.as_str())
                .filter(|n| n.ends_with(".map"))
                .collect();
            let rules = BTreeMap::from(Rule::ALL);
            write!(
                to,
                "{{\n\"schema\":1,\n\"maps\":{},\n\"rules\":{},",
                json(&names)?,
                json(&rules)?
            )
            .map_err(io)?;
            write!(to, "\n\"fixed\":[],\n\"pipelines\":[\n").map_err(io)?;
            // Each entry after the first has a comma before it, whichever kind the first is.
            let mut between = "";
            for shader in self.computes() {
                let entry = Entry {
                    desc: PipelineDesc::Compute(ComputeDesc { cs: shader.id }),
                    rules: BTreeSet::from([Rule::ComputeShader]),
                    tags: BTreeSet::new(),
                    fixed: [],
                    maps: shader.maps,
                };
                write!(to, "{between}{}", json(&entry)?).map_err(io)?;
                between = ",\n";
            }
            for (desc, (uses, maps)) in draws {
                let entry = Entry {
                    desc,
                    rules: uses.iter().map(|u| u.0).collect(),
                    tags: uses
                        .iter()
                        .map(|u| String::from_utf8_lossy(&u.1).into_owned())
                        .collect(),
                    fixed: [],
                    maps: maps.count_ones() as usize,
                };
                write!(to, "{between}{}", json(&entry)?).map_err(io)?;
                between = ",\n";
            }
            let shaders: Vec<_> = self.shaders.values().collect();
            write!(to, "\n],\n\"shaders\":{},", json(&shaders)?).map_err(io)?;
            writeln!(
                to,
                "\n\"texts\":{},\n\"not_listed\":{}}}",
                json(texts)?,
                json(&NOT_LISTED)?
            )
            .map_err(io)
        })
    }

    /// The bytes of every shader that the list uses.
    fn codes(&self) -> Result<Codes> {
        let mut used: BTreeSet<ShaderId> = self
            .draws
            .keys()
            .flat_map(|d| [Some(d.vs), d.ps])
            .flatten()
            .collect();
        used.extend(self.computes().map(|s| s.id));
        let mut codes = Codes::new();
        for map in &self.maps {
            let here = || {
                used.iter().filter_map(|id| {
                    Some((*id, self.shaders.get(id).filter(|s| s.map == map.name)?))
                })
            };
            if here().next().is_some() {
                codes.extend(mapped(&map.path, |data| {
                    here()
                        .map(|(id, s)| (id, data[s.at..s.at + s.bytes].to_vec()))
                        .collect::<Vec<_>>()
                })?);
            }
        }
        used.iter().try_for_each(|id| code(&codes, *id).map(drop))?;
        Ok(codes)
    }

    /// What the rules tried and could not list, and the shaders that none of them asks for, by the place they sit in.
    fn left_out(&self) -> LeftOut {
        let mut all = LeftOut::new();
        for (why, n) in self.maps.iter().flat_map(|m| &m.draws.skipped) {
            *all.entry(why.clone()).or_default() += n;
        }
        let used: BTreeSet<ShaderId> = self
            .draws
            .keys()
            .flat_map(|d| [Some(d.vs), d.ps])
            .flatten()
            .collect();
        let idle = |s: &&ShaderEntry| s.stage != Stage::Compute && !used.contains(&s.id);
        for shader in self.shaders.values().filter(idle) {
            let banks: Vec<_> = self
                .maps
                .iter()
                .filter_map(|m| m.seats.get(&shader.id))
                .collect();
            let seats: BTreeSet<_> = banks.iter().copied().flatten().collect();
            for seat in &seats {
                *all.entry(format!("unused: {seat}")).or_default() += 1;
            }
            if seats.is_empty() {
                let place = match banks.is_empty() {
                    true => "outside the shader banks",
                    false => "in a shader bank, but in no material",
                };
                let why = format!("unused: {:?} shader {place}", shader.stage);
                *all.entry(why).or_default() += 1;
            }
        }
        left_out::bare_shapes(self.draws.keys().map(Draw::bound), &mut all);
        all
    }

    fn summary(&self) {
        let mut stages = BTreeMap::new();
        for s in self.shaders.values() {
            *stages.entry(s.stage).or_insert(0usize) += 1;
        }
        let used: BTreeSet<ShaderId> = self
            .draws
            .keys()
            .flat_map(|d| [Some(d.vs), d.ps])
            .flatten()
            .collect();
        println!(
            "{} different shaders by stage: {stages:?}; {} used by a listed draw",
            self.shaders.len(),
            used.len()
        );
        println!("draws by rule:");
        for (rule, text) in Rule::ALL {
            let n = self
                .draws
                .values()
                .filter(|(uses, _)| uses.iter().any(|u| u.0 == rule))
                .count();
            println!("  {n:>7}  {text}");
        }
        println!("left out:");
        for (why, n) in self.left_out() {
            println!("  {n:>7}  {why}");
        }
        println!(
            "TOTAL: {} draw and {} compute pipelines",
            self.draws.len(),
            self.computes().count()
        );
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn json(value: &(impl Serialize + ?Sized)) -> Result<String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

type Codes = BTreeMap<ShaderId, Vec<u8>>;

fn code(codes: &Codes, id: ShaderId) -> Result<&[u8]> {
    let code = codes.get(&id).map(Vec::as_slice);
    code.ok_or_else(|| format!("the bytes of shader {id} were not read"))
}

/// Every shader in the order of their names: its length in 4 bytes, then its bytes.
fn write_pack(codes: &Codes, out: &Path) -> Result<()> {
    replace(out, |to| {
        for code in codes.values() {
            let size = u32::try_from(code.len()).map_err(|e| e.to_string())?;
            to.write_all(&size.to_le_bytes())
                .and_then(|()| to.write_all(code))
                .map_err(io)?;
        }
        Ok(())
    })
}

/// Written beside the old file and moved into place, so a stopped run leaves no half file.
fn replace(out: &Path, fill: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    let mut half = out.as_os_str().to_owned();
    half.push(".part");
    let half = PathBuf::from(half);
    let file = File::create(&half).map_err(|e| format!("{}: {e}", half.display()))?;
    let mut to = std::io::BufWriter::new(file);
    fill(&mut to)?;
    to.flush().map_err(io)?;
    std::fs::rename(&half, out).map_err(|e| format!("{}: {e}", out.display()))
}

/// Every map on its own, several at a time.
fn read_maps(paths: &[PathBuf], engine: &Engine, films: bool) -> Result<Vec<OneMap>> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let work = || {
        let mut done = Vec::new();
        while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push(one_map(path, engine, films));
        }
        done
    };
    let mut done = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        let done = threads
            .into_iter()
            .flat_map(|t| t.join().expect("a worker does not panic"));
        done.collect::<Result<Vec<_>>>()
    })?;
    done.sort_by(|a, b| a.name.cmp(&b.name));
    // Two maps must not give one name to two shaders either.
    let mut names: BTreeMap<ShaderId, u64> = BTreeMap::new();
    for (map, (id, f)) in done
        .iter()
        .flat_map(|m| m.shaders.iter().map(move |s| (m, s)))
    {
        if *names.entry(*id).or_insert(f.sum) != f.sum {
            return Err(format!(
                "{}: two different shaders are named {id}",
                map.name
            ));
        }
    }
    Ok(done)
}

fn run(game: &Game, collection: &Path, compiled: &Path, out: &Path) -> Result<()> {
    let folder = collection.join(game.folder);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder.join("maps"))
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "map"));
    paths.sort();

    let dll = folder.join(format!("{}.dll", game.folder));
    let (texts, engine) = mapped(&dll, |file| (texts(file), Engine::read(file, game.layouts)))?;
    let engine = engine.map_err(|e| format!("{}: {e}", dll.display()))?;
    if texts.len() != 5 {
        return Err(format!(
            "{} startup texts in {}, not 5",
            texts.len(),
            dll.display()
        ));
    }
    let unknown: Vec<_> = rules::surfaces()
        .into_iter()
        .filter(|s| engine.formats(s).is_none_or(<[u32]>::is_empty))
        .collect();
    if unknown != game.without {
        return Err(format!(
            "the rules name surfaces that this game does not have: {unknown:?}, expected {:?}",
            game.without
        ));
    }

    let done = read_maps(&paths, &engine, game.films)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let texts_of_engine = compiled_texts(compiled, &engine)?;
    if !done.iter().any(|m| m.name == game.starter) {
        return Err(format!("no map {}", game.starter));
    }
    let starter = join(
        done.iter()
            .filter(|m| m.name == game.starter)
            .chain(&texts_of_engine)
            .collect(),
    );
    let whole = join(done.iter().chain(&texts_of_engine).collect());
    for (list, name) in [(&whole, "pipelines"), (&starter, "starter")] {
        let codes = list.codes()?;
        list.write(&engine, &texts, &codes, &out.join(format!("{name}.json")))?;
        write_pack(&codes, &out.join(format!("{name}.pack")))?;
        println!(
            "\n{name}: {} maps, {} shaders packed",
            list.maps.len(),
            codes.len()
        );
        list.summary();
    }
    left_out::write(&out.join("left-out.tsv"), &whole.left_out())?;
    let broken: usize = done.iter().map(|m| m.broken).sum();
    let without: Vec<&str> = done
        .iter()
        .filter(|m| !m.has_tags)
        .map(|m| m.name.as_str())
        .collect();
    println!(
        "\nfiles without tags of their own: {without:?}; {broken} broken containers; {} startup texts",
        texts.len()
    );
    Ok(())
}
