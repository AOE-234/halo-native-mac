//! Leaves out of a game's folder of pipelines what no draw can be given (`hn_metal::lists`), and shows that nothing else
//! went. `offline/shorten.zsh` does the steps in their order.
//!
//! The old folder is only read. The new one gets everything that lies in it, with these differences in the pieces that the
//! app loads: a shorter package, `pipelines.json` with what the package has, `asked.json` with what was asked for before,
//! and the maps' lists in `drawn` with the marks of what is left. A piece that loses nothing keeps its archive.
use crate::list::{Named, PipelineList, Shaders, read, write};
use hn_abi::pipeline::PipelineDesc;
use hn_metal::{lists::Lists, stamp::Stamp};
use hn_shaders::{Res, dxbc::Dxbc, package::Package, sha256, state};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const MANIFEST: &str = "manifest.json";
const SUMS: &str = "SHA256SUMS";
const LIST: &str = "pipelines.json";
const ASKED: &str = "asked.json";

/// The folder whose pieces the app loads: Halo CE and Halo 2 have it inside, beside their first lists.
fn home(root: &Path) -> PathBuf {
    let played = root.join("played");
    match played.is_dir() {
        true => played,
        false => root.to_owned(),
    }
}
fn named(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}
/// All files below, by their path from `root`, sorted.
fn files(root: &Path) -> Res<Vec<PathBuf>> {
    let (mut found, mut left) = (vec![], vec![root.to_owned()]);
    while let Some(dir) = left.pop() {
        for file in fs::read_dir(&dir).map_err(named(&dir))? {
            let path = file.map_err(named(&dir))?.path();
            match path.is_dir() {
                true => left.push(path),
                false => found.push(path.strip_prefix(root).map_err(|e| e.to_string())?.into()),
            }
        }
    }
    found.sort();
    Ok(found)
}
fn copy(from: &Path, to: &Path) -> Res<()> {
    let dir = to.parent().unwrap_or(to);
    fs::create_dir_all(dir).map_err(named(dir))?;
    fs::copy(from, to).map(drop).map_err(named(from))
}

/// A piece without what no draw can be given.
fn shorten_part(from: &Path, to: &Path, package: &Path, short: &Package) -> Res<()> {
    let asked = Some(from.join(ASKED)).filter(|f| f.is_file());
    copy(&asked.unwrap_or(from.join(LIST)), &to.join(ASKED))?;
    let kept: HashSet<&str> = short
        .entries
        .iter()
        .flat_map(|e| &e.names)
        .map(|n| &**n)
        .collect();
    let list = PipelineList::load(&from.join(LIST))?;
    let of = list.pipelines.len();
    let pipelines: Vec<Named> = list
        .pipelines
        .into_iter()
        .filter(|p| kept.contains(&*p.name))
        .collect();
    if pipelines.len() != kept.len() {
        return Err(format!(
            "{}: {LIST} is not the list of its package",
            from.display()
        ));
    }
    let source = format!(
        "{}: {} of {of} that a draw can be given",
        list.source,
        pipelines.len()
    );
    let list = PipelineList {
        schema: 1,
        source,
        pipelines,
    };
    write(
        &to.join(LIST),
        &serde_json::to_vec(&list).map_err(|e| e.to_string())?,
    )?;
    write(
        &to.join(package.file_name().unwrap_or_default()),
        &short.write(),
    )
}

/// `shorten FROM TO`. TO must not exist, and does only when all of its lists are written. It has no manifest yet.
pub fn shorten(args: &[String]) -> Res<()> {
    let [from, to] = args else {
        return Err("shorten FROM TO".into());
    };
    let (from, to) = (Path::new(from), Path::new(to));
    let new = PathBuf::from(format!("{}.new", to.display()));
    if to.exists() || new.exists() {
        return Err(format!(
            "{} or {} is there already",
            to.display(),
            new.display()
        ));
    }
    let (old, lists) = (home(from), Lists::open(&home(from))?);
    let inside = old.strip_prefix(from).map_err(|e| e.to_string())?;
    let packages = lists.shorter()?;
    // Before anything is written: the short ones answer as the whole ones do.
    lists.answers_like(&Lists::of(
        packages.iter().cloned().map(Into::into).collect(),
    )?)?;
    let mut done = HashSet::new();
    for ((dir, package), short) in hn_metal::folder::parts(&old)?.into_iter().zip(packages) {
        let part = dir.strip_prefix(from).map_err(|e| e.to_string())?;
        let whole = Package::read(&read(&package)?)?;
        let what = format!(
            "{} -> {} pipelines, {} -> {} shaders",
            whole.entries.len(),
            short.entries.len(),
            whole.functions.len(),
            short.functions.len()
        );
        println!("{}: {what}", dir.display());
        if short == whole {
            continue; // Copied below as it is.
        }
        done.extend(
            files(&dir.join("archive"))?
                .into_iter()
                .map(|f| part.join("archive").join(f)),
        );
        done.extend([LIST, ASKED, SUMS].map(|f| part.join(f)));
        done.insert(
            package
                .strip_prefix(from)
                .map_err(|e| e.to_string())?
                .into(),
        );
        if !short.entries.is_empty() {
            fs::create_dir_all(new.join(part)).map_err(named(&new))?;
            shorten_part(&dir, &new.join(part), &package, &short)?;
        }
    }
    let drawn = Path::new("drawn");
    for file in files(from)? {
        let written_last =
            file == inside.join(MANIFEST) || file.starts_with(inside) && file.ends_with(SUMS);
        if done.contains(&file) || written_last {
            continue;
        }
        if file.parent() == Some(drawn) {
            let text = marks(&lists, &read(&from.join(&file))?)?;
            fs::create_dir_all(new.join(drawn)).map_err(named(&new))?;
            write(&new.join(&file), text.as_bytes())?;
        } else {
            copy(&from.join(&file), &new.join(&file))?;
        }
    }
    fs::rename(&new, to).map_err(named(&new))?;
    let (listed, different) = lists.counts();
    println!("{}: {listed} -> {different}", to.display());
    Ok(())
}

/// A map's list with the marks of what is left. The newest lines are the last ones, and stay it. One that no pipeline of
/// this game has is left out: it takes nothing out of the archives.
fn marks(lists: &Lists, text: &[u8]) -> Res<String> {
    let (mut seen, mut lines) = (HashSet::new(), vec![]);
    for line in String::from_utf8_lossy(text).lines().rev() {
        let Some(mark) = Some(line)
            .filter(|l| l.len() == 16)
            .and_then(|l| u64::from_str_radix(l, 16).ok())
        else {
            continue;
        };
        for now in lists.marks_now(mark)? {
            if seen.insert(now) {
                lines.push(format!("{now:016x}\n"));
            }
        }
    }
    lines.reverse();
    Ok(lines.concat())
}

fn sum(file: &Path) -> Res<String> {
    Ok(sha256::file(file)?.to_string())
}

/// `manifest FROM TO`: once every piece of TO has its archive, the manifest and the sums, in the form that FROM has them.
pub fn manifest(args: &[String]) -> Res<()> {
    let [from, to] = args else {
        return Err("manifest FROM TO".into());
    };
    let (root, from, to) = (Path::new(to), home(Path::new(from)), PathBuf::from(to));
    let to = to.join(
        from.strip_prefix(Path::new(&args[0]))
            .map_err(|e| e.to_string())?,
    );
    let list = from.join(MANIFEST);
    if list.is_file() {
        let wrong = || format!("{}: of no known form", list.display());
        let mut all: Value = serde_json::from_slice(&read(&list)?).map_err(|e| e.to_string())?;
        let shards = all["shards"].as_array_mut().ok_or_else(wrong)?;
        let (mut total, mut left) = (0, vec![]);
        for mut shard in std::mem::take(shards) {
            let name = shard
                .get("dir")
                .or(shard.get("directory"))
                .and_then(Value::as_str);
            let dir = to.join(name.ok_or_else(wrong)?);
            if !dir.is_dir() {
                continue; // Nothing of it was left.
            }
            let archive = format!("archive/{}", Stamp::read(&dir.join("archive"))?.archive);
            let mut package = files(&dir)?
                .into_iter()
                .filter(|f| f.extension().is_some_and(|e| e == "package"));
            let package = dir.join(package.next().ok_or_else(wrong)?);
            let count = Package::read(&read(&package)?)?.names();
            if let Some(sums) = shard["sha256"].as_object_mut() {
                let names: Vec<String> = sums.keys().cloned().collect();
                sums.clear();
                for name in names {
                    let name = if name.ends_with(".mtl4archive") {
                        archive.clone()
                    } else {
                        name
                    };
                    sums.insert(name.clone(), sum(&dir.join(&name))?.into());
                }
            } else {
                shard["sha256"] = sum(&dir.join(&archive))?.into();
                shard["stamp_sha256"] = sum(&dir.join("archive/stamp"))?.into();
                shard["package_sha256"] = sum(&package)?.into();
                shard["archive"] = archive.into();
            }
            shard["pipelines"] = count.into();
            total += count;
            left.push(shard);
        }
        all["shards"] = left.into();
        all["pipelines"] = total.into();
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        write(&to.join(MANIFEST), format!("{text}\n").as_bytes())?;
    }
    // Those of the pieces first: the one of the whole folder has them too.
    let mut sums: Vec<PathBuf> = files(&from)?
        .into_iter()
        .filter(|f| f.ends_with(SUMS))
        .collect();
    sums.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
    for file in sums {
        let dir = to.join(file.parent().unwrap_or(Path::new("")));
        if !dir.is_dir() {
            continue;
        }
        let mut lines = String::new();
        for one in files(&dir)?.into_iter().filter(|f| f != Path::new(SUMS)) {
            lines += &format!("{}  {}\n", sum(&dir.join(&one))?, one.display());
        }
        write(&dir.join(SUMS), lines.as_bytes())?;
    }
    println!("{}: whole", root.display());
    Ok(())
}

/// `finds ARCHIVE LIST.json...`: the app finds every pipeline of these lists in this folder, by the same look-up.
pub fn finds(args: &[String]) -> Res<()> {
    let [archive, asked @ ..] = args else {
        return Err("finds ARCHIVE LIST.json...".into());
    };
    let lists = Lists::open(&home(Path::new(archive)))?;
    let (mut total, mut lost) = (0, vec![]);
    for file in asked {
        let list = PipelineList::load(Path::new(file))?;
        total += list.pipelines.len();
        lost.extend(list.pipelines.into_iter().filter(|p| !lists.has(&p.desc)));
    }
    let (listed, different) = lists.counts();
    println!(
        "{total} listed, {} of them not among the {different} different of {listed} in {archive}",
        lost.len()
    );
    for p in lost.iter().take(5) {
        println!("  missing: {}: {:?}", p.name, p.desc);
    }
    match lost.is_empty() && total > 0 && different > 0 {
        true => Ok(()),
        false => Err("a list that the archive has not".into()),
    }
}

/// `same OLD NEW`: whatever a draw asks for, the app gets the same pipeline from both, byte for byte, or none from both.
pub fn same(args: &[String]) -> Res<()> {
    let [old, new] = args else {
        return Err("same OLD NEW".into());
    };
    let open = |root: &String| Lists::open(&home(Path::new(root)));
    let (old, new) = (open(old)?, open(new)?);
    let same = old.answers_like(&new)?;
    println!(
        "{} -> {} listed, the same {same} answers",
        old.counts().0,
        new.counts().0
    );
    Ok(())
}

/// `asked ARCHIVE PACK...`: no entry of this folder has an element in its layout that its vertex shader does not take. The
/// graphics layer asks without such elements (`state::as_asked`), so that entry could never be found. The Direct3D shaders
/// come from these packs; one that is in none is an error, not a pass.
pub fn asked(args: &[String]) -> Res<()> {
    let [archive, packs @ ..] = args else {
        return Err("asked ARCHIVE PACK...".into());
    };
    let mut shaders = Shaders::default();
    packs
        .iter()
        .try_for_each(|p| shaders.add_pack(Path::new(p)))?;
    let (mut judged, mut vertex, mut wrong) = (0, HashSet::new(), vec![]);
    for (_, package) in hn_metal::folder::parts(&home(Path::new(archive)))? {
        for e in Package::read(&read(&package)?)?.entries {
            let PipelineDesc::Render(r) = &e.desc else {
                continue;
            };
            let mut layout = r.input_layout.clone();
            // Nothing to leave out of an empty one. The lit smoke's shaders, which are our own, have only such.
            if !layout.is_empty() {
                state::as_asked(&mut layout, &Dxbc::parse(shaders.get(r.vs)?)?)?;
            }
            judged += 1;
            vertex.insert(r.vs);
            if layout != r.input_layout {
                wrong.push(e.names.join(", "));
            }
        }
    }
    println!(
        "{judged} draws with {} vertex shaders judged, {} have an element that their shader does not read",
        vertex.len(),
        wrong.len()
    );
    match wrong.is_empty() && judged > 0 {
        true => Ok(()),
        false => Err(format!(
            "never found: {:?}",
            wrong.iter().take(5).collect::<Vec<_>>()
        )),
    }
}
