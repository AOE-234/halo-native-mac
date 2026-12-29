//! Extract Classic draw rules and keep unobserved shader tests separate.
mod anniversary;
#[path = "../../hn-h2-pipelines/src/asked.rs"]
mod asked;
#[path = "../../hn-h2-pipelines/src/first.rs"]
mod first;
mod fixed;
mod generic;
#[path = "../../hn-pipelines/src/left_out.rs"]
mod left_out;
mod list;
mod live;
mod rules;
mod scene;

use hn_abi::pipeline::ShaderId;
use hn_shaders::{
    bytes::{Reader, Writer},
    dxbc::Dxbc,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_ulong,
    fs,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Pack = BTreeMap<ShaderId, Vec<u8>>;

#[link(name = "z")]
unsafe extern "C" {
    fn uncompress2(out: *mut u8, len: *mut c_ulong, src: *const u8, size: *mut c_ulong) -> i32;
}

fn add(pack: &mut Pack, bytes: &[u8]) -> Result<ShaderId> {
    let id = Dxbc::parse(bytes)?.id;
    if let Some(old) = pack.get(&id) {
        if old != bytes {
            return Err(format!("different shaders with id {id}").into());
        }
    } else {
        pack.insert(id, bytes.to_vec());
    }
    Ok(id)
}

fn inflate(src: &[u8], expected: usize) -> Result<Vec<u8>> {
    if expected > 64 << 20 {
        return Err("cache block exceeds 64 MiB".into());
    }
    let mut raw = vec![0; expected];
    let (mut out, mut used) = (expected as c_ulong, src.len() as c_ulong);
    // SAFETY: disjoint, sized slices live for this call. Both sizes checked after it.
    let status = unsafe { uncompress2(raw.as_mut_ptr(), &mut out, src.as_ptr(), &mut used) };
    if status != 0 || out != expected as c_ulong || used != src.len() as c_ulong {
        return Err(format!("bad cache block ({status})").into());
    }
    Ok(raw)
}

// Header, block directory with variable-sized key lists, then exactly one zlib stream per block.
fn cache(
    data: &[u8],
    pack: &mut Pack,
    sources: &BTreeMap<String, u32>,
) -> Result<anniversary::Family> {
    let mut head = Reader::new(data);
    let blocks = head.u32()?;
    let items = head.u32()? as usize;
    let size = head.u32()? as usize;
    if head.u32()? != 1 || size > data.len() {
        return Err("invalid cache header".into());
    }
    let mut streams = Reader::new(&data[data.len() - size..]);
    let mut dir = Reader::new(
        &data[16..data
            .len()
            .checked_sub(size)
            .filter(|n| *n >= 16)
            .ok_or("invalid directory")?],
    );
    let mut count = 0;
    let mut entries = BTreeMap::new();
    for _ in 0..blocks {
        let src = streams.raw(dir.u32()? as usize)?;
        let n = dir.u32()? as usize;
        let mut lengths = Vec::new();
        for _ in 0..n {
            let key = dir.u32()?;
            lengths.push((key, dir.u32()? as usize));
            if dir.u32()? != 0 {
                return Err("unexpected cache entry flags".into());
            }
        }
        count += n;
        let expected = lengths.iter().map(|t| t.1).sum::<usize>();
        let raw = inflate(src, expected)?;
        let mut body = Reader::new(&raw);
        for (key, len) in lengths {
            let entry = body.raw(len)?;
            if !entry.starts_with(b"DXBC") && entry.windows(4).any(|w| w == b"DXBC") {
                return Err("unparsed nested shader".into());
            }
            if entries.insert(key, entry.to_vec()).is_some() {
                return Err("duplicate SDC key".into());
            }
        }
        body.end()?;
    }
    dir.end()?;
    streams.end()?;
    if count != items {
        return Err("cache item count".into());
    }
    anniversary::Family::read(entries, pack, sources)
}
fn write_json(path: &Path, data: &impl serde::Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec(data)?)?;
    Ok(())
}
fn shader_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    anniversary::files(&fs::read(
        root.join("prebuild/paks/initial_textures.s3dpak"),
    )?)
}
/// HALO1, OUT: what the game has of its Anniversary shaders, in the files that Halo 2's have in `build/h2`. For the
/// recorder of missing texts and `compile_texts.zsh`.
fn shipped(root: &Path, out: &Path) -> Result<()> {
    use hn_shaders::sha256::sha256;
    let mut pack = Pack::new();
    let families = families(root, &mut pack)?;
    let choices: BTreeMap<_, _> = families.iter().map(|(n, f)| (n, f.choices())).collect();
    let mut shaders = Writer::default();
    for code in pack.values() {
        shaders.bytes(code);
    }
    let (mut text, mut places) = (vec![], BTreeMap::new());
    for (name, bytes) in shader_files(root)? {
        let place = (text.len(), bytes.len(), sha256(&bytes).to_string());
        places.insert(name, place);
        text.extend(bytes);
    }
    fs::create_dir_all(out)?;
    write_json(&out.join("permutations.json"), &choices)?;
    fs::write(out.join("shaders.pack"), shaders.0)?;
    write_json(&out.join("sources.json"), &places)?;
    fs::write(out.join("sources.pack"), text)?;
    println!("{} source files", places.len());
    Ok(())
}
/// The shader caches of the Anniversary renderer, by file name.
fn families(root: &Path, pack: &mut Pack) -> Result<BTreeMap<String, anniversary::Family>> {
    let mut hits = 0;
    let mut families = BTreeMap::new();
    let sources = anniversary::sources(&shader_files(root)?);
    for entry in fs::read_dir(root.join("prebuild/shaders_2_cache/prebuild"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "sdc") && path.metadata()?.len() > 0 {
            let family = cache(&fs::read(&path)?, pack, &sources)
                .map_err(|e| format!("{} {e}", path.display()))?;
            hits += family.len();
            families.insert(
                path.file_stem()
                    .and_then(|n| n.to_str())
                    .ok_or("SDC name")?
                    .to_string(),
                family,
            );
        }
    }
    println!(
        "SDC {} unique, {hits} occurrences, {} source references verified in {} families",
        pack.len(),
        families.values().map(|f| f.references).sum::<usize>(),
        families.len()
    );
    if (pack.len(), hits) != (8343, 13108) {
        return Err("cache inventory changed".into());
    }
    Ok(families)
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [word, root, boot, probes, work] = args.as_slice()
        && word == "live"
    {
        let [root, boot, probes, work] = [root, boot, probes, work].map(Path::new);
        return live::build(root, boot, probes, work);
    }
    if let [word, root, out] = args.as_slice()
        && word == "shipped"
    {
        return shipped(Path::new(root), Path::new(out));
    }
    let [root, prep, out, map] = args.as_slice() else {
        return Err("expected HALO1 PREP OUT MAP_FILENAME".into());
    };
    let (root, prep, out) = (Path::new(root), Path::new(prep), Path::new(out));
    let mut pack = Pack::new();
    let families = families(root, &mut pack)?;
    let anniversary: BTreeSet<_> = pack.keys().copied().collect();
    let mut classic = BTreeSet::new();
    for (name, count) in [("vsh.bin", 65), ("psh.bin", 8)] {
        let bytes = fs::read(root.join("shaders").join(name))?;
        let mut r = Reader::new(&bytes);
        for _ in 0..count {
            classic.insert(add(&mut pack, r.bytes()?)?);
        }
        r.end()?;
    }
    let variants = generic::fx(
        &fs::read(root.join("shaders/fx.bin"))?,
        &mut pack,
        &mut classic,
    )?;
    let mut surfaces = generic::Surfaces::new();
    let maps = generic::maps(&root.join("maps"), &variants, &mut surfaces)?;
    let selected = maps
        .get(map.to_str().ok_or("invalid map name")?)
        .ok_or("unknown map")?;
    let text = fixed::build(prep)?;
    for code in text.shaders() {
        classic.insert(add(&mut pack, code)?);
    }
    let mut all = classic.clone();
    all.extend(variants.values().copied());
    all.extend(&anniversary);
    classic.extend(selected);
    let mut bytes = Writer::default();
    for code in pack.values() {
        bytes.bytes(code);
    }
    println!(
        "{} shader ids, {} fixed texts, {} generic keys, {} maps, {} starter ids",
        pack.len(),
        text.len(),
        variants.len(),
        maps.len(),
        classic.len()
    );
    let full = list::make(&pack, &all, "CE validation, all shipped shaders")?;
    let starter = list::make(
        &pack,
        &classic,
        &format!("CE classic validation, {}", map.to_string_lossy()),
    )?;
    if let Some(path) = std::env::var_os("HN_CE_COMBINED_LIST") {
        let data = list::combined(&full, &starter)?;
        if fs::read(out.join("signatures.json"))? != serde_json::to_vec(&full)?
            || fs::read(out.join("starter.json"))? != serde_json::to_vec(&starter)?
        {
            return Err("CE lists differ".into());
        }
        return write_json(Path::new(&path), &data);
    }
    if let Some(dir) = std::env::var_os("HN_CE_VERIFY_ARCHIVE") {
        if fs::read(out.join("signatures.json"))? != serde_json::to_vec(&full)?
            || fs::read(out.join("starter.json"))? != serde_json::to_vec(&starter)?
            || fs::read(out.join("maps.json"))? != serde_json::to_vec(&maps)?
            || fs::read(out.join("shaders.pack"))? != bytes.0
            || fs::read(out.join("texts.bin"))? != text.write()
        {
            return Err("CE validation inputs differ from re-extraction".into());
        }
        list::audit(&full, &starter, Path::new(&dir), &text)?;
        let archive = std::env::var_os("HN_CE_FULL_ARCHIVE").ok_or("HN_CE_FULL_ARCHIVE not set")?;
        let archive = Path::new(&archive);
        let (draws, all, evidence) = rules::generate(root, &pack, &families, &text, &surfaces)?;
        let fixed = serde_json::to_vec(&draws)?;
        if fs::read(out.join("pipelines.json"))? != fixed
            || fs::read(archive.join("pipelines.json"))? != fixed
            || fs::read(archive.join("list.json"))? != serde_json::to_vec(&all)?
            || fs::read(archive.join("evidence.json"))? != evidence
            || fs::read(archive.join("texts.bin"))? != text.write()
        {
            return Err("CE rule evidence differs from re-extraction".into());
        }
        return rules::audit(archive, &all, &pack);
    }
    fs::create_dir_all(out)?;
    let (draws, validation, evidence) = rules::generate(root, &pack, &families, &text, &surfaces)?;
    fs::write(out.join("evidence.json"), evidence)?;
    write_json(&out.join("list.json"), &validation)?;
    write_json(&out.join("pipelines.json"), &draws)?;
    fs::write(out.join("shaders.pack"), bytes.0)?;
    fs::write(out.join("texts.bin"), text.write())?;
    write_json(&out.join("maps.json"), &maps)?;
    write_json(&out.join("signatures.json"), &full)?;
    write_json(&out.join("starter.json"), &starter)?;
    Ok(())
}
fn main() -> std::process::ExitCode {
    if let Err(e) = run() {
        eprintln!("CE shader extraction stopped: {e}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bad_headers() {
        for size in [0, 1, 15, 16, 128] {
            assert!(cache(&vec![0; size], &mut Pack::new(), &BTreeMap::new()).is_err());
        }
    }
}
