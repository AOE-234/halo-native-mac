//! The archives of the large games as a match opens them: a few pipelines ahead, others when they are drawn with. Each in
//! a process of its own, where the compiler and Metal's caches are out of reach, because Apple's driver counts for a
//! process and says what it has to say on standard error. A folder that is not on this Mac is passed over.
use hn_abi::{ShaderArchive, pipeline::PipelineDesc, services::Pipeline};
use hn_metal::{
    Sealed,
    archive::{Archive, Confirmed, MOST_AHEAD, Written, mark},
    device, folder,
    index::Index,
    stamp::{Stamp, os_build},
};
use hn_shaders::package::{Package, Recipe};
use hn_shaders::state::pixel_variant;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

const GAME: &str = "HN_LARGE_GAME";
const LIMIT: &str = "exceeded compiled variants footprint limit";
/// More than a match on one map draws with (work/reports/66).
const AHEAD: usize = 4_000;
const LATE: usize = 1_000;
/// So many pipelines a map draws with, or a few more.
const MAP: usize = 200;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn folder_of(game: &str) -> Option<PathBuf> {
    let git = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(repository())
        .output()
        .ok()?;
    let git = PathBuf::from(String::from_utf8(git.stdout).ok()?.trim_end());
    let build = std::env::var_os("HN_BUILD").map(PathBuf::from);
    let build = build.unwrap_or(git.parent()?.join("build"));
    let folder = build.join(format!("{game}-archive"));
    folder.is_dir().then_some(folder)
}

fn in_a_process_of_its_own(game: &str) {
    start("one_game", game);
}
fn start(test: &str, game: &str) {
    if folder_of(game).is_none() {
        eprintln!("no archive of {game} on this Mac: not checked");
        return;
    }
    let run = Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(repository().join("tools/step0-shaders/no-compile.sb"))
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(GAME, game)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout) + String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    assert!(said.contains("game looked at"), "{said}");
    // Who looks at all of a large game reaches it, and lets each pipeline go again. A match must not.
    assert!(test == "all_of_one_game" || !said.contains(LIMIT), "{said}");
    println!("{said}");
}

#[test]
fn halo_ce() {
    in_a_process_of_its_own("h1");
}
#[test]
fn halo_2() {
    in_a_process_of_its_own("h2");
}
#[test]
fn halo_4() {
    in_a_process_of_its_own("h4");
}
#[test]
fn groundhog() {
    in_a_process_of_its_own("gh");
}
#[test]
fn reach() {
    in_a_process_of_its_own("reach");
}
#[test]
fn halo_3() {
    in_a_process_of_its_own("halo3");
}
#[test]
fn odst() {
    in_a_process_of_its_own("odst");
}

fn confirmed(root: &Path, app: &str) -> Vec<(Confirmed, Sealed)> {
    let roots = [root.to_owned(), root.join("played")];
    let there = roots.iter().filter(|r| r.is_dir());
    let all = there.map(|r| folder::confirm(r, &os_build().unwrap(), app).unwrap());
    all.flatten().collect()
}

/// The engine draws while the files are still being opened: it gets every pipeline it asks for, the same one whoever took
/// it out, and none is called missing. For the map's own only the files that have them are opened.
fn asked_too_early(root: &Path, app: &str, listed: &[PipelineDesc]) {
    let shards = confirmed(root, app);
    let packages: Vec<&Sealed> = shards.iter().map(|(_, p)| p).collect();
    let index = Index::of(&packages).unwrap();
    // One after the other from one place in the list, as they lie in one file.
    let some = &listed[listed.len() / 2..][..MAP];
    let map = some.iter().map(mark).collect();
    let archive = Archive::begin(&device().unwrap(), shards, index, Some(&map)).unwrap();
    assert_eq!((archive.ahead(), archive.files().0), (0, 0));
    if listed.len() > MOST_AHEAD {
        archive.take_ahead();
        let (open, all) = archive.files();
        assert!(open <= 3 && open < all, "{open} of {all} files opened");
        assert_eq!(archive.missing().count(), 0);
    }
    let there = Arc::new(Mutex::new(0));
    let tell = |n| {
        let there = there.clone();
        move || *there.lock().unwrap() += n
    };
    archive.when_there(tell(1));
    assert_eq!(*there.lock().unwrap(), 0, "told before every file was open");
    let all = listed.iter().step_by(listed.len() / 300);
    let ask = || {
        all.clone()
            .map(|d| archive.find(d).unwrap())
            .collect::<Vec<_>>()
    };
    let (one, other) = std::thread::scope(|s| {
        s.spawn(|| archive.open_rest().unwrap());
        let one = s.spawn(ask);
        (ask(), one.join().unwrap())
    });
    assert_eq!(one, other);
    let (open, all) = archive.files();
    assert_eq!((open, archive.missing().count()), (all, 0));
    archive.when_there(tell(10));
    assert_eq!(*there.lock().unwrap(), 11, "each is told once");
}

/// Every pipeline that the table has, looked up once: before a version closes, 1 to 20 s a game.
#[test]
#[ignore = "takes a minute: cargo test --release -p hn-metal --test large_games -- --ignored every_"]
fn every_pipeline_of_every_game_is_there() {
    let games = ["h1", "h2", "h4", "gh", "reach", "halo3", "odst"];
    std::thread::scope(|s| {
        for game in games {
            s.spawn(move || start("all_of_one_game", game));
        }
    });
}
#[test]
#[ignore = "started by the one above"]
fn all_of_one_game() {
    let Ok(game) = std::env::var(GAME) else {
        return;
    };
    let app = if game == "h1" { "h1-ce" } else { "0.1.0" };
    let shards = confirmed(&folder_of(&game).unwrap(), app);
    let packages: Vec<&Sealed> = shards.iter().map(|(_, p)| p).collect();
    let index = Index::of(&packages).unwrap();
    let different = index.len();
    // None ahead, so that the driver lets each go again.
    let none = HashSet::new();
    let archive = Archive::begin(&device().unwrap(), shards, index, Some(&none)).unwrap();
    let looked = archive.try_all().unwrap();
    assert_eq!(looked, different);
    // And each description that is listed leads to one of them.
    let lost = archive
        .entries()
        .filter(|e| archive.entry(&e.desc).is_none());
    assert_eq!(lost.count(), 0);
    println!("{game} game looked at: {looked} different pipelines, each is there");
}

/// The engine is already loading when a file turns out to be gone, or a pipeline not to be in it: both are said, and
/// nobody is told that everything is there.
#[test]
fn what_is_not_there_is_named_although_the_engine_has_begun() {
    if folder_of("odst").is_none() {
        eprintln!("no archive of odst on this Mac: not checked");
        return;
    }
    let from = folder_of("odst").unwrap();
    let to = std::env::temp_dir().join(format!("hn-not-there-{}", std::process::id()));
    std::fs::create_dir_all(to.join("archive")).unwrap();
    let old = Stamp::read(&from.join("archive")).unwrap();
    std::fs::copy(
        old.archive_path(&from.join("archive")),
        old.archive_path(&to.join("archive")),
    )
    .unwrap();
    // One more pipeline than the archive has: a draw of the list without its blending, to four samples.
    let mut package = confirmed(&from, "0.1.0")[0].1.read().unwrap();
    let mut more = package
        .entries
        .iter()
        .find(|e| matches!(e.recipe, Recipe::Render { samples: 1, .. }))
        .unwrap()
        .clone();
    let (PipelineDesc::Render(r), Recipe::Render { samples, .. }) =
        (&mut more.desc, &mut more.recipe)
    else {
        unreachable!()
    };
    (r.sample_count, *samples) = (4, 4);
    more.names = vec!["not built".into()];
    let asked = more.desc.clone();
    package.entries.push(more);
    let package = Package::new(package.functions, package.entries).unwrap();
    std::fs::write(to.join("odst.package"), package.write()).unwrap();
    let mut stamp = old.clone();
    stamp.key.package = package.digest;
    stamp.write(&to.join("archive")).unwrap();
    let begin = || {
        let shards = confirmed(&to, "0.1.0");
        let index = Index::of(&[&shards[0].1]).unwrap();
        Archive::begin(&device().unwrap(), shards, index, None).unwrap()
    };

    let archive = begin();
    archive.open_rest().unwrap();
    let missing: Vec<_> = archive.missing().map(|(e, _)| e.names).collect();
    assert_eq!(missing, [["not built"]]);
    assert!(archive.find(&asked).is_none());

    let (archive, told) = (begin(), Arc::new(Mutex::new(false)));
    std::fs::remove_file(stamp.archive_path(&to.join("archive"))).unwrap();
    let tell = told.clone();
    archive.when_there(move || *tell.lock().unwrap() = true);
    let why = archive.open_rest().unwrap_err();
    assert!(why.contains(&stamp.archive), "{why}");
    assert!(!*told.lock().unwrap() && archive.find(&asked).is_none());
    if std::env::var_os("HN_KEEP").is_none() {
        std::fs::remove_dir_all(&to).unwrap();
    }
}

#[test]
#[ignore = "started by the others, in a process of its own"]
fn one_game() {
    let Ok(game) = std::env::var(GAME) else {
        return;
    };
    let root = folder_of(&game).unwrap();
    let app = if game == "h1" { "h1-ce" } else { "0.1.0" };
    let shards = confirmed(&root, app).into_iter();
    let shards: Vec<_> = shards.map(|(c, p)| (c, p.read().unwrap())).collect();
    let listed: Vec<PipelineDesc> = shards
        .iter()
        .flat_map(|(_, p)| p.entries.iter().map(|e| e.desc.clone()))
        .collect();
    let written = Written::of(shards.iter().map(|(_, p)| p));
    let plain = |desc: &PipelineDesc| written.key(desc.clone());
    let mut variants = HashMap::with_capacity(listed.len());
    for desc in &listed {
        if let PipelineDesc::Render(r) = desc
            && r.ps.is_some()
        {
            let variant = pixel_variant(r);
            let first = variants.entry(plain(desc)).or_insert(variant);
            assert_eq!(*first, variant, "one name, two pixel shaders: {desc:?}");
        }
    }
    let different: HashSet<PipelineDesc> = listed.iter().map(plain).collect();
    // Those with one key must be made of the same converted shaders, for the same targets. That they also blend alike is
    // the test beside `key`.
    let mut made = HashMap::new();
    for (_, p) in &shards {
        for e in &p.entries {
            let PipelineDesc::Render(r) = &e.desc else {
                continue;
            };
            let Recipe::Render {
                vertex,
                fragment,
                colors,
                topology,
                samples,
                alpha_to_coverage,
            } = &e.recipe
            else {
                panic!("{:?} is no draw", e.names);
            };
            let name = |f: u32| p.functions[f as usize].name.as_str();
            let formats: Vec<u32> = colors.iter().map(|c| c.format).collect();
            let depth = r.dsv_format != 0;
            let now = (
                name(*vertex),
                fragment.map(name),
                (formats, depth),
                (*topology, *samples, *alpha_to_coverage),
            );
            let first = made.entry(plain(&e.desc)).or_insert_with(|| now.clone());
            assert_eq!(*first, now, "{:?}", e.desc);
        }
    }
    drop(made);
    // Spread over the whole list, so that every piece and every kind is among them.
    let step = listed.len() / (AHEAD + LATE);
    let some: Vec<&PipelineDesc> = listed.iter().step_by(step.max(1)).collect();
    let (ahead, late) = some.split_at(AHEAD.min(some.len()));
    let map: HashSet<u64> = ahead.iter().map(|d| mark(d)).collect();
    let early: HashSet<PipelineDesc> = ahead.iter().map(|d| plain(d)).collect();
    asked_too_early(&root, app, &listed);
    let archive = Archive::open_for(&device().unwrap(), shards, &map).unwrap();
    assert_eq!(archive.missing().count(), 0);
    // A pipeline that two pieces have counts and is taken out once.
    assert_eq!(archive.count(), different.len());
    let small = listed.len() <= MOST_AHEAD;
    let taken = archive.ahead();
    assert_eq!(taken, if small { different.len() } else { early.len() });

    let told = Arc::new(Mutex::new(vec![]));
    let hears = told.clone();
    archive.tell_of_late_ones(move |m| hears.lock().unwrap().push(m));
    let found: Vec<Pipeline> = ahead.iter().map(|d| archive.require(d)).collect();
    assert_eq!(archive.ahead(), taken, "one of the map's was looked up");
    let mut new = HashSet::new();
    for desc in late {
        let one = archive.require(desc);
        assert_eq!(archive.find(desc), Some(one), "taken out twice");
        assert!(archive.entry(desc).is_some());
        if !small && !early.contains(&plain(desc)) {
            new.insert(plain(desc));
        }
    }
    let told = told.lock().unwrap();
    assert_eq!(told.len(), new.len(), "each late one is told once");
    let marked = listed.iter().filter(|d| told.contains(&mark(d)));
    assert_eq!(marked.map(plain).collect::<HashSet<_>>(), new);
    assert_eq!(archive.ahead(), taken + new.len());

    // Depth without a stencil, or no depth buffer at all, where the list only has depth with one.
    let (mut without, mut none, mut own) = (0, 0, vec![]);
    for (desc, with) in ahead.iter().zip(&found) {
        let PipelineDesc::Render(r) = desc else {
            continue;
        };
        if r.dsv_format != 20 {
            continue;
        }
        let bound = |dsv_format| {
            let mut r = r.clone();
            r.dsv_format = dsv_format;
            PipelineDesc::Render(r)
        };
        let listed = |d: &PipelineDesc| different.contains(&plain(d));
        if !listed(&bound(40)) {
            assert_eq!(archive.find(&bound(40)), Some(*with));
            assert!(archive.entry(&bound(40)).is_some());
            without += 1;
        }
        if !listed(&bound(0)) && !(r.ps.is_none() && r.rtv_formats.is_empty()) {
            match archive.find(&bound(0)) {
                Some(one) => {
                    assert_eq!(one, *with);
                    none += 1;
                }
                None => own.extend(r.ps),
            }
        }
    }
    assert!(without > 100);
    // Only a pixel shader with a depth of its own needs another pipeline then, and few have one. Halo 2 fills depth
    // buffers that way: by the original code, 710 of its 116,174 draws with depth and a pixel shader, 10 of them here.
    let most = if game == "h2" { 10 } else { 8 };
    assert!(own.len() <= most, "a depth of their own: {own:?}");
    println!(
        "{game} game looked at: {} listed, {} different, {taken} ahead, {} late, {none} also without a depth buffer, {} not, longest {:?}; not: {own:?}",
        listed.len(),
        different.len(),
        new.len(),
        own.len(),
        archive.times().1
    );
}
