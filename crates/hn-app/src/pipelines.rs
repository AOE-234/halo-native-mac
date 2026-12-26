//! A game's ready-built pipelines: found, confirmed and opened, or built anew once when macOS has changed.
//!
//! In the app, `Pipelines` has a folder for each game. A folder is one archive or several, and may have a second such
//! folder in it, `played`, for what a list of the first kind lacked.
//!
//! A large game has more pipelines than Apple's driver keeps room for, and the driver counts all that a process ever took
//! out, also those it let go again. So a match takes out what its map is known to draw with ([`drawn`]) and looks the
//! rest up when it is drawn with. That every pipeline is there is found out in the warm-up's process ([`check`]).
use crate::{games::Game, metal, note, options::Options, read};
use hn_abi::{HostError, HostResult, ShaderArchive};
use hn_menu::{Report, Why};
use hn_metal::{
    archive::{Archive, Confirmed, MOST_AHEAD},
    drawn::{self, Notes},
    folder, prepare,
    stamp::{Key, Stamp, os_build, why_rebuild},
};
use hn_shaders::package::Package;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// One archive and the list it was built from.
struct Part {
    package: PathBuf,
    shipped: PathBuf,
    /// Where this Mac's own goes, if it needs one.
    own: PathBuf,
}

/// The game's folder. `--archive` may also name it directly.
pub fn folder(o: &Options, game: &Game) -> PathBuf {
    let below = o.folders.archive.join(game.id);
    match below.is_dir() {
        true => below,
        false => o.folders.archive.clone(),
    }
}
fn roots(folder: &Path) -> Vec<PathBuf> {
    let more = folder.join("played");
    [Some(folder.to_owned()), more.is_dir().then_some(more)]
        .into_iter()
        .flatten()
        .collect()
}

fn parts(o: &Options, game: &Game) -> HostResult<Vec<Part>> {
    let own = o.folders.private.join("Pipelines").join(game.id);
    let mut all = vec![];
    for (n, root) in roots(&folder(o, game)).iter().enumerate() {
        for (m, (dir, package)) in folder::parts(root).map_err(metal)?.into_iter().enumerate() {
            all.push(Part {
                package,
                shipped: dir.join("archive"),
                own: own.join(format!("{n}-{m:02}")),
            });
        }
    }
    Ok(all)
}

struct Wanted {
    os: String,
    gpu: String,
}
impl Wanted {
    fn new() -> HostResult<Self> {
        Ok(Self {
            os: os_build().map_err(metal)?,
            gpu: hn_metal::gpu_name(&hn_metal::device().map_err(metal)?),
        })
    }
    fn key(&self, game: &Game, package: &Package) -> Key {
        Key {
            os: self.os.clone(),
            gpu: self.gpu.clone(),
            package: package.digest,
            app: game.stamped.into(),
        }
    }
}

/// Use a single selection for every piece of the game, including played/.
fn unfit(all: &[Part], want: &Wanted, app: &str) -> Option<String> {
    all.iter().find_map(|p| match Stamp::read(&p.shipped) {
        Err(why) => Some(why),
        Ok(s) => Key {
            os: want.os.clone(),
            gpu: want.gpu.clone(),
            app: app.into(),
            package: s.key.package,
        }
        .change(&s.key),
    })
}

fn package(p: &Part) -> HostResult<Package> {
    let bad = |why: String| {
        HostError(format!(
            "{}: {why}. Copy the app again.",
            p.package.display()
        ))
    };
    Package::read(&read(&p.package).map_err(|e| bad(e.0))?).map_err(bad)
}

struct Job {
    engine: &'static str,
    part: usize,
    count: usize,
}

struct Selection {
    own: bool,
    ready: Vec<(Option<Confirmed>, Package)>,
    jobs: Vec<Job>,
    why: String,
}

fn select(o: &Options, game: &Game, all: &[Part], want: &Wanted) -> HostResult<Selection> {
    let shipped = match unfit(all, want, game.stamped) {
        Some(why) => Err(why),
        None => roots(&folder(o, game))
            .iter()
            .map(|root| folder::confirm(root, &want.os, game.stamped))
            .collect::<Result<Vec<_>, _>>(),
    };
    match shipped {
        Ok(shards) => Ok(Selection {
            own: false,
            ready: shards
                .into_iter()
                .flatten()
                .map(|(c, p)| (Some(c), p))
                .collect(),
            jobs: Vec::new(),
            why: String::new(),
        }),
        Err(why) => {
            // A good stamp does not establish that the archive is intact. Never
            // ask the stamp-only question again after a checksum failure.
            let mut jobs = Vec::new();
            let mut ready = Vec::new();
            for (part, p) in all.iter().enumerate() {
                let package = package(p)?;
                let c = Stamp::read(&p.own)
                    .ok()
                    .filter(|s| s.key == want.key(game, &package))
                    .and_then(|_| Confirmed::new(&p.own, &package, &want.os, game.stamped).ok());
                if c.is_none() {
                    jobs.push(Job {
                        engine: game.id,
                        part,
                        count: package.entries.len(),
                    });
                }
                ready.push((c, package));
            }
            Ok(Selection {
                own: true,
                ready,
                jobs,
                why,
            })
        }
    }
}

fn command(o: &Options, engine: &str, part: usize) -> HostResult<Command> {
    let mut cmd = Command::new(std::env::current_exe().map_err(failed)?);
    cmd.arg("prepare")
        .args(["--engine", engine, "--part"])
        .arg(part.to_string());
    o.folders.words(&mut cmd);
    Ok(cmd)
}
fn failed(e: std::io::Error) -> HostError {
    HostError(format!("preparing pictures: {e}"))
}

fn awake() -> impl Drop {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};
    let info = NSProcessInfo::processInfo();
    let token = info.beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiated | NSActivityOptions::IdleSystemSleepDisabled,
        ns_string!("Preparing Halo graphics"),
    );
    struct End<F: FnOnce()>(Option<F>);
    impl<F: FnOnce()> Drop for End<F> {
        fn drop(&mut self) {
            if let Some(end) = self.0.take() {
                end();
            }
        }
    }
    // SAFETY: this is the exact token from the matching begin call, ended once.
    End(Some(move || unsafe { info.endActivity(&token) }))
}

/// Each compiler sees one shard, one pipeline at a time. Replacing the
/// process keeps the same worker slot and opens the result without compiler state.
pub fn prepare(o: &Options, game: &Game) -> HostResult<()> {
    use hn_shaders::sha256::{self, Digest};
    use std::os::unix::process::CommandExt;
    let _awake = awake();
    let all = parts(o, game)?;
    let want = Wanted::new()?;
    let Some(part) = o.part else {
        if o.verify_part.is_some() {
            return Err(HostError("verification needs --part".into()));
        }
        let mut jobs = Vec::new();
        for (part, p) in all.iter().enumerate() {
            let package = package(p)?;
            if why_rebuild(&p.own, &want.key(game, &package)).is_some() {
                jobs.push(Job {
                    engine: game.id,
                    part,
                    count: package.entries.len(),
                });
            }
        }
        return rebuild(o, jobs, "nothing is prepared yet");
    };
    let p = all
        .get(part)
        .ok_or_else(|| HostError(format!("{} has no part {part}", game.id)))?;
    let package = package(p)?;
    let key = want.key(game, &package);
    let device = hn_metal::device().map_err(metal)?;
    if let Some(sent) = &o.verify_part {
        let sum = sent
            .split_once('/')
            .filter(|(_, d)| Digest::parse(d) == Some(package.digest))
            .and_then(|(a, _)| Digest::parse(a))
            .ok_or_else(|| HostError("the package changed during preparation".into()))?;
        let new = prepare::candidate_path(&p.own);
        let outcome =
            hn_metal::archive::verify_candidate(&device, &new, sum, &package).and_then(|()| {
                prepare::install_verified(&p.own, &new, key, package.entries.len(), sum)
            });
        if let Err(e) = outcome {
            let _ = std::fs::remove_file(&new);
            return Err(metal(e));
        }
        if o.report {
            println!("{}", Report::Built(package.entries.len()).to_line());
        }
        return Ok(());
    }
    // Another launch may have finished the same piece since it was scheduled.
    if why_rebuild(&p.own, &key).is_none() {
        if o.report {
            println!("{}", Report::Built(package.entries.len()).to_line());
        }
        return Ok(());
    }
    let entries: Vec<_> = package.entries.iter().collect();
    let mut tell = |done: usize, total: usize| {
        if done < total && o.report && done.is_multiple_of(20) {
            println!("{}", Report::Built(done).to_line());
        } else if !o.report && done.is_multiple_of(500) {
            note(&format!("preparing: {done} of {total}"));
        }
    };
    let new = prepare::candidate(&p.own, &device, &package, &entries, &mut tell).map_err(metal)?;
    let sum = match sha256::file(&new) {
        Ok(sum) => sum,
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            return Err(metal(e));
        }
    };
    let mut check = match command(o, game.id, part) {
        Ok(check) => check,
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
    };
    if o.report {
        check.arg("--report");
    }
    let err = check
        .arg("--verify-part")
        .arg(format!("{sum}/{}", package.digest))
        .exec();
    let _ = std::fs::remove_file(&new);
    Err(failed(err))
}

fn run_job(o: &Options, job: &Job, mut advance: impl FnMut(usize)) -> HostResult<()> {
    let mut child = command(o, job.engine, job.part)?
        .arg("--report")
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut previous = 0;
    let mut error = None;
    // Drain and reap even after a bad progress line, before returning to the menu.
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        match line
            .map_err(failed)
            .and_then(|line| Report::from_line(&line).map_err(HostError))
        {
            Ok(Report::Built(n)) if (previous..=job.count).contains(&n) => {
                advance(n - previous);
                previous = n;
            }
            _ => {
                error = Some(HostError(format!(
                    "bad progress for {} part {}",
                    job.engine, job.part
                )))
            }
        }
    }
    let status = child.wait().map_err(failed)?;
    if !status.success() || previous != job.count {
        return Err(HostError(format!(
            "{} part {} preparation failed ({status}, {previous} of {})",
            job.engine, job.part, job.count
        )));
    }
    error.map_or(Ok(()), Err)
}

fn rebuild(o: &Options, mut jobs: Vec<Job>, why: &str) -> HostResult<()> {
    use std::sync::Mutex;
    if jobs.is_empty() {
        return Ok(());
    }
    let _awake = awake();
    jobs.sort_by_key(|j| std::cmp::Reverse(j.count));
    let total = jobs.iter().map(|j| j.count).sum();
    if o.report {
        println!(
            "{}",
            Report::Rebuild {
                why: Why::from_words(why),
                total
            }
            .to_line()
        );
    } else {
        note(&format!("preparing the pictures of the game: {why}"));
    }
    let workers = jobs.len().min(3);
    let queue = Mutex::new(jobs.into_iter());
    let done = Mutex::new(0usize);
    let error = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if error.lock().unwrap().is_some() {
                        break;
                    }
                    let Some(job) = queue.lock().unwrap().next() else {
                        break;
                    };
                    let result = run_job(o, &job, |delta| {
                        let mut n = done.lock().unwrap();
                        *n += delta;
                        if o.report {
                            println!("{}", Report::Built(*n).to_line());
                        } else if *n == total || *n / 500 != (*n - delta) / 500 {
                            note(&format!("preparing: {n} of {total}"));
                        }
                    });
                    if let Err(e) = result {
                        error.lock().unwrap().get_or_insert(e);
                        break;
                    }
                }
            });
        }
    });
    error.into_inner().unwrap().map_or(Ok(()), Err)
}

// The get-ready process names exactly what it confirmed, even when a shipped
// stamp looks current but its file failed. The subsequent warm-up is sequential.
// A match's process has not gone through [`ensure`], so [`confirmed`] says it too.
static PRIVATE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// From here on [`name`] reads the stamps of this Mac's own archives of the game in `folder`.
fn uses_own(folder: PathBuf) {
    let mut all = PRIVATE.lock().unwrap();
    if !all.contains(&folder) {
        all.push(folder);
    }
}

pub fn ensure(o: &Options, games: &[&'static Game]) -> HostResult<()> {
    let want = Wanted::new()?;
    let mut jobs = Vec::new();
    let mut why = String::new();
    let mut private = Vec::new();
    for &game in games {
        let all = parts(o, game)?;
        let selected = select(o, game, &all, &want)?;
        if selected.own {
            private.push(folder(o, game));
        }
        if !selected.jobs.is_empty() && why.is_empty() {
            why = selected.why;
        }
        jobs.extend(selected.jobs);
    }
    rebuild(o, jobs, &why)?;
    *PRIVATE.lock().unwrap() = private;
    Ok(())
}

fn confirmed(o: &Options, game: &'static Game) -> HostResult<Vec<(Confirmed, Package)>> {
    let all = parts(o, game)?;
    let want = Wanted::new()?;
    let selected = select(o, game, &all, &want)?;
    rebuild(o, selected.jobs, &selected.why)?;
    if selected.own {
        uses_own(folder(o, game));
    }
    selected
        .ready
        .into_iter()
        .zip(all)
        .map(|((ready, package), p)| {
            let c = match ready {
                Some(c) => c,
                None => Confirmed::new(&p.own, &package, &want.os, game.stamped).map_err(metal)?,
            };
            Ok((c, package))
        })
        .collect()
}

/// The game's pipelines for the match the options name: those its map is known to draw with are taken out, and all of a
/// small game's.
pub fn open(o: &Options, game: &'static Game) -> HostResult<&'static Archive> {
    let own = drawn::file(
        &o.folders.private.join("Pipelines").join(game.id),
        o.start.map,
    );
    let known = [drawn::file(&folder(o, game), o.start.map), own.clone()];
    let known = drawn::read(&known, MOST_AHEAD);
    let device = hn_metal::device().map_err(metal)?;
    let archive = Archive::open_for(&device, confirmed(o, game)?, &known).map_err(metal)?;
    archive.require_all();
    let (ahead, all) = (archive.ahead(), ShaderArchive::count(&archive));
    if ahead < all {
        note(&format!(
            "{ahead} pipelines taken out for map {}, {} more are looked up when they are drawn with",
            o.start.map,
            all - ahead
        ));
        let notes = Notes::open(&own).map_err(metal)?;
        archive.tell_of_late_ones(move |mark| notes.add(mark));
    }
    Ok(Box::leak(Box::new(archive)))
}

/// Takes every pipeline of the game out of the archives once and stops if one is missing. For a process that does not
/// play: afterwards the driver has no room left. Of a small game [`open`] takes them all out itself.
pub fn check(o: &Options, game: &'static Game) -> HostResult<()> {
    let all = confirmed(o, game)?;
    if all.iter().map(|(_, p)| p.entries.len()).sum::<usize>() <= MOST_AHEAD {
        return Ok(());
    }
    let device = hn_metal::device().map_err(metal)?;
    let archive = Archive::open_for(&device, all, &Default::default()).map_err(metal)?;
    archive.require_all();
    let looked = archive.try_all().map_err(metal)?;
    note(&format!(
        "{}: {} pipelines, all in the archives",
        game.id,
        archive.ahead() + looked
    ));
    Ok(())
}

/// Goes up when the warm-up does more than before, so that a Mac that has done the old one does the new one too.
const WARM_UP: u32 = 3;

/// Names the archives of a game on this macOS and the warm-up, for the note that it is done.
pub fn name(o: &Options, game: &Game) -> HostResult<String> {
    let want = Wanted::new()?;
    let all = parts(o, game)?;
    let own = PRIVATE.lock().unwrap().contains(&folder(o, game))
        || unfit(&all, &want, game.stamped).is_some();
    let mut words = format!("{} warm-up {WARM_UP}", want.os);
    for p in &all {
        let stamp = Stamp::read(if own { &p.own } else { &p.shipped }).map_err(metal)?;
        words += &format!(" {}", stamp.checksum);
    }
    Ok(words)
}
#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::sha256::sha256;
    use std::fs;

    #[test]
    fn changed_bytes_or_version_select_a_private_rebuild_without_opening_metal() {
        let root = std::env::temp_dir().join(format!("hn-selection-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut o =
            Options::read(&["--game".into(), "/g".into(), "--part".into(), "0".into()]).unwrap();
        assert_eq!(o.part, Some(0));
        o.folders.archive = root.join("shipped");
        o.folders.private = root.join("private");
        let game = crate::games::by_id("halo3").unwrap();
        let dir = o.folders.archive.join("archive");
        fs::create_dir_all(&dir).unwrap();
        let package = Package::new(vec![], vec![]).unwrap();
        fs::write(o.folders.archive.join("test.package"), package.write()).unwrap();
        let want = Wanted {
            os: "build".into(),
            gpu: "gpu".into(),
        };
        let mut stamp = Stamp {
            key: want.key(game, &package),
            archive: "a.mtl4archive".into(),
            checksum: sha256(b"good"),
            pipelines: 0,
        };
        stamp.write(&dir).unwrap();
        let file = stamp.archive_path(&dir);
        fs::write(&file, b"good").unwrap();
        let all = parts(&o, game).unwrap();
        let plan = || select(&o, game, &all, &want).unwrap();
        assert!(!plan().own);
        fs::write(&file, b"bad!").unwrap();
        assert_eq!(plan().jobs.len(), 1);
        fs::write(&file, b"good").unwrap();
        stamp.key.app = "older".into();
        stamp.write(&dir).unwrap();
        assert_eq!(plan().jobs.len(), 1);
        fs::create_dir_all(&all[0].own).unwrap();
        stamp.key.app = game.stamped.into();
        stamp.write(&all[0].own).unwrap();
        fs::write(stamp.archive_path(&all[0].own), b"good").unwrap();
        assert!(plan().own && plan().jobs.is_empty());
        stamp.write(&dir).unwrap();
        assert!(!plan().own);
        fs::write(&all[0].package, b"broken").unwrap();
        assert!(
            select(&o, game, &all, &want)
                .err()
                .unwrap()
                .0
                .contains("Copy the app again")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// A match's process does not call [`ensure`]. It must still name the archives as the menu's did, or every match
    /// after a repair repeats the warm-up.
    #[test]
    fn a_match_that_opens_the_rebuilt_archive_names_it_as_the_menu_did() {
        let root = std::env::temp_dir().join(format!("hn-own-archive-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut o = Options::read(&["--game".into(), "/g".into()]).unwrap();
        o.folders.archive = root.join("shipped");
        o.folders.private = root.join("private");
        let game = crate::games::by_id("halo3").unwrap();
        fs::create_dir_all(o.folders.archive.join("archive")).unwrap();
        let package = Package::new(vec![], vec![]).unwrap();
        fs::write(o.folders.archive.join("test.package"), package.write()).unwrap();
        let want = Wanted::new().unwrap();
        let part = parts(&o, game).unwrap().remove(0);
        let write = |dir: &Path, bytes: &[u8]| {
            fs::create_dir_all(dir).unwrap();
            let stamp = Stamp {
                key: want.key(game, &package),
                archive: "a.mtl4archive".into(),
                checksum: sha256(bytes),
                pipelines: 0,
            };
            stamp.write(dir).unwrap();
            fs::write(stamp.archive_path(dir), bytes).unwrap();
            stamp
        };
        let shipped = write(&part.shipped, b"shipped");
        let own = write(&part.own, b"rebuilt");
        let mine = folder(&o, game);
        let noted = || {
            let all = PRIVATE.lock().unwrap();
            all.iter().filter(|f| **f == mine).count()
        };
        let names = |stamp: &Stamp| {
            let name = name(&o, game).unwrap();
            name.ends_with(&stamp.checksum.to_string())
        };

        // Both are good: the app's own is used, and nothing is noted.
        assert_eq!(confirmed(&o, game).unwrap().len(), 1);
        assert!(noted() == 0 && names(&shipped));
        // The app's is damaged, which its stamp does not show.
        fs::write(shipped.archive_path(&part.shipped), b"damaged").unwrap();
        assert!(names(&shipped));
        for _ in 0..2 {
            assert_eq!(confirmed(&o, game).unwrap().len(), 1);
            assert!(noted() == 1 && names(&own));
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
