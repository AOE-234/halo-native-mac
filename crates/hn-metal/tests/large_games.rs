//! The archives of the large games as a match opens them: a few pipelines ahead, others when they are drawn with. Each in
//! a process of its own, where the compiler and Metal's caches are out of reach, because Apple's driver counts for a
//! process and says what it has to say on standard error. A folder that is not on this Mac is passed over.
use hn_abi::{ShaderArchive, pipeline::PipelineDesc, services::Pipeline};
use hn_metal::{
    archive::{Archive, MOST_AHEAD, mark},
    device, folder,
    stamp::os_build,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

const GAME: &str = "HN_LARGE_GAME";
const LIMIT: &str = "exceeded compiled variants footprint limit";
/// More than a match on one map draws with (work/reports/66).
const AHEAD: usize = 4_000;
const LATE: usize = 1_000;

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
    let folder = git.parent()?.join(format!("build/{game}-archive"));
    folder.is_dir().then_some(folder)
}

fn in_a_process_of_its_own(game: &str) {
    if folder_of(game).is_none() {
        eprintln!("no archive of {game} on this Mac: not checked");
        return;
    }
    let run = Command::new("/usr/bin/sandbox-exec")
        .arg("-f")
        .arg(repository().join("tools/step0-shaders/no-compile.sb"))
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "one_game", "--ignored", "--nocapture"])
        .env(GAME, game)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout) + String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    assert!(said.contains("game looked at"), "{said}");
    assert!(!said.contains(LIMIT), "{said}");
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

#[test]
#[ignore = "started by the others, in a process of its own"]
fn one_game() {
    let Ok(game) = std::env::var(GAME) else {
        return;
    };
    let root = folder_of(&game).unwrap();
    let app = if game == "h1" { "h1-ce" } else { "0.1.0" };
    let mut shards = vec![];
    for root in [root.clone(), root.join("played")] {
        if root.is_dir() {
            shards.extend(folder::confirm(&root, &os_build().unwrap(), app).unwrap());
        }
    }
    let listed: Vec<PipelineDesc> = shards
        .iter()
        .flat_map(|(_, p)| p.entries.iter().map(|e| e.desc.clone()))
        .collect();
    let different: HashSet<&PipelineDesc> = listed.iter().collect();
    // Spread over the whole list, so that every piece and every kind is among them.
    let step = listed.len() / (AHEAD + LATE);
    let some: Vec<&PipelineDesc> = listed.iter().step_by(step.max(1)).collect();
    let (ahead, late) = some.split_at(AHEAD.min(some.len()));
    let map: HashSet<u64> = ahead.iter().map(|d| mark(d)).collect();
    let archive = Archive::open_for(&device().unwrap(), shards, &map).unwrap();
    assert_eq!(archive.missing().count(), 0);
    // A pipeline that two pieces have counts and is taken out once.
    assert_eq!(archive.count(), different.len());
    let small = listed.len() <= MOST_AHEAD;
    let taken = archive.ahead();
    assert_eq!(taken, if small { different.len() } else { map.len() });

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
        if !small && !map.contains(&mark(desc)) {
            new.insert(mark(desc));
        }
    }
    let told = told.lock().unwrap();
    assert_eq!(told.len(), new.len(), "each late one is told once");
    assert_eq!(told.iter().copied().collect::<HashSet<_>>(), new);
    assert_eq!(archive.ahead(), taken + new.len());

    // Depth without a stencil where the list only has depth with one.
    let mut without = 0;
    for (desc, with) in ahead.iter().zip(&found) {
        let PipelineDesc::Render(r) = desc else {
            continue;
        };
        let mut r = r.clone();
        r.dsv_format = 40;
        let alone = PipelineDesc::Render(r);
        if matches!(desc, PipelineDesc::Render(r) if r.dsv_format == 20)
            && !different.contains(&alone)
        {
            assert_eq!(archive.find(&alone), Some(*with));
            assert!(archive.entry(&alone).is_some());
            without += 1;
        }
    }
    assert!(without > 100);
    println!(
        "{game} game looked at: {} listed, {} different, {taken} ahead, {} late, longest {:?}",
        listed.len(),
        different.len(),
        new.len(),
        archive.longest
    );
}
