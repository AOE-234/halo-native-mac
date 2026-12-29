//! A game's ready-built pipelines: found, confirmed and opened, or built anew once when macOS has changed.
//!
//! In the app, `Pipelines` has a folder for each game. A folder is one archive or several, and may have a second such
//! folder in it, `played`, for what a list of the first kind lacked. Halo 1 and 2 have only the second: no draw in play
//! ever used the first (`bundle.zsh`).
//!
//! A large game has more pipelines than Apple's driver keeps room for, and the driver counts all that a process ever took
//! out, also those it let go again. So a match takes out what its map is known to draw with ([`drawn`]) and looks the
//! rest up when it is drawn with. That every pipeline is there is found out in the warm-up's process ([`check`]).
use crate::{games::Game, helpers, metal, note, options::Options};
use hn_abi::{HostError, HostResult, stop};
use hn_mcc::ahead;
use hn_menu::{Report, Why};
use hn_metal::{
    Sealed,
    archive::{Archive, Confirmed, MOST_AHEAD},
    drawn::{self, Notes},
    folder,
    index::{self, Index},
    prepare,
    seen::Seen,
    stamp::{Key, Stamp, os_build, why_rebuild},
};
use hn_shaders::sha256::Digest;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::channel,
    time::Instant,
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
/// The folders with archives. `played` is always number 1, so that what this Mac has built of its own keeps its name.
/// With neither there, the game's folder itself is named, and opening it says what is wrong.
fn roots(folder: &Path) -> Vec<(usize, PathBuf)> {
    let more = folder.join("played");
    let more = more.is_dir().then_some((1, more));
    let first = more.is_none() || folder::holds_archives(folder);
    first
        .then(|| (0, folder.to_owned()))
        .into_iter()
        .chain(more)
        .collect()
}

fn parts(o: &Options, game: &Game) -> HostResult<Vec<Part>> {
    let own = o.folders.private.join("Pipelines").join(game.id);
    let mut all = vec![];
    for (n, root) in roots(&folder(o, game)) {
        for (m, (dir, package)) in folder::parts(&root).map_err(metal)?.into_iter().enumerate() {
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
    fn key(&self, game: &Game, package: Digest) -> Key {
        Key {
            os: self.os.clone(),
            gpu: self.gpu.clone(),
            package,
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

/// What was read in full of this game before, on this macOS and with this app.
fn seen(o: &Options, game: &Game, want: &Wanted) -> Seen {
    let app = std::env::current_exe().unwrap_or_default();
    Seen::open(note_of_seen(&o.folders.private, game.id), &want.os, &app)
}
fn note_of_seen(private: &Path, game: &str) -> PathBuf {
    private.join("Graphics read").join(game)
}
/// After a match that stopped: a disk can give back other bytes than were written, and nothing but reading shows it. The
/// next start or match of this game reads all of its files again.
pub fn read_again(private: &Path, game: &str) {
    Seen::forget(&note_of_seen(private, game));
}

/// Every file of the game was read in full before, and none has changed since: then nothing but the stamps is read. Gives
/// the archives, and whether they are this Mac's own. `None`: something has to be looked at.
fn known(
    o: &Options,
    game: &Game,
    all: &[Part],
    want: &Wanted,
    seen: &Seen,
) -> Option<(bool, Vec<Confirmed>)> {
    let lists = roots(&folder(o, game));
    let mut lists = lists.iter().map(|(_, root)| root.join(folder::MANIFEST));
    let own = unfit(all, want, game.stamped).is_some();
    let good = |p: &Part| {
        let dir = if own { &p.own } else { &p.shipped };
        Confirmed::known(dir, &want.key(game, seen.sum(&p.package)?), seen)
    };
    // The list of the app's own archives names the sum of each stamp as well. They were compared, and neither has changed.
    let listed = |p: &Part| seen.sum(&p.shipped.join("stamp")).is_some();
    let sharded = all.iter().all(listed);
    let read = own || lists.all(|list| !list.exists() || sharded && seen.sum(&list).is_some());
    if !read || all.is_empty() {
        return None;
    }
    Some((own, all.iter().map(good).collect::<Option<_>>()?))
}

fn package(p: &Part, seen: &Seen) -> HostResult<Sealed> {
    let bad = |why: String| HostError(format!("{why}. Copy the app again."));
    Sealed::open(&p.package, seen).map_err(bad)
}

struct Job {
    engine: &'static str,
    part: usize,
    count: usize,
    /// What the shipped one takes on the disk. This Mac's own is about as large.
    size: u64,
}

struct Selection {
    own: bool,
    ready: Vec<(Option<Confirmed>, Sealed)>,
    jobs: Vec<Job>,
    why: String,
}

fn select(
    o: &Options,
    game: &Game,
    all: &[Part],
    want: &Wanted,
    seen: &Seen,
) -> HostResult<Selection> {
    let shipped = match unfit(all, want, game.stamped) {
        Some(why) => Err(why),
        None => roots(&folder(o, game))
            .iter()
            .map(|(_, root)| folder::confirm_seen(root, &want.os, game.stamped, seen))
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
                let package = package(p, seen)?;
                let c = Stamp::read(&p.own)
                    .ok()
                    .filter(|s| s.key == want.key(game, package.digest))
                    .and_then(|_| {
                        Confirmed::seen(&p.own, package.digest, &want.os, game.stamped, seen).ok()
                    });
                if c.is_none() {
                    jobs.push(Job {
                        engine: game.id,
                        part,
                        count: package.count().map_err(metal)?.0,
                        size: size(p),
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
    use hn_shaders::sha256;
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
            let package = package(p, &Seen::default())?;
            if why_rebuild(&p.own, &want.key(game, package.digest)).is_some() {
                jobs.push(Job {
                    engine: game.id,
                    part,
                    count: package.count().map_err(metal)?.0,
                    size: size(p),
                });
            }
        }
        return rebuild(o, jobs, "nothing is prepared yet");
    };
    let p = all
        .get(part)
        .ok_or_else(|| HostError(format!("{} has no part {part}", game.id)))?;
    let package = package(p, &Seen::default())?.read().map_err(metal)?;
    let key = want.key(game, package.digest);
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

fn run_job(o: &Options, job: &Job, advance: impl FnMut(usize)) -> HostResult<()> {
    let mut worker = command(o, job.engine, job.part)?;
    follow(helpers::mine(&mut worker).arg("--report"), job, advance)
}

/// Passes on what a worker says of its trouble, and gives its last words.
fn last_words(from: impl std::io::Read) -> String {
    let mut last = String::new();
    // To its end, whatever it says: a full pipe would hold the worker up.
    for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let _ = writeln!(std::io::stderr(), "{line}");
        if !line.trim().is_empty() {
            last = line.trim().into();
        }
    }
    last
}

fn follow(worker: &mut Command, job: &Job, mut advance: impl FnMut(usize)) -> HostResult<()> {
    let mut child = worker
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let trouble = child.stderr.take().unwrap();
    let trouble = std::thread::spawn(move || last_words(trouble));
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
    let trouble = trouble.join().unwrap_or_default();
    if let Some(why) = trouble
        .strip_prefix("stopped: ")
        .filter(|_| !status.success())
    {
        return Err(HostError(format!(
            "{} part {}: {why}",
            job.engine, job.part
        )));
    }
    if !status.success() || previous != job.count {
        return Err(HostError(format!(
            "{} part {} preparation failed ({status}, {previous} of {})",
            job.engine, job.part, job.count
        )));
    }
    error.map_or(Ok(()), Err)
}

fn size(p: &Part) -> u64 {
    let stamp = Stamp::read(&p.shipped).ok();
    let file = stamp.and_then(|s| std::fs::metadata(s.archive_path(&p.shipped)).ok());
    file.map_or(0, |f| f.len())
}
/// The free space of the disk with this folder, with what macOS clears away by itself when somebody needs room.
fn free(folder: &Path) -> Option<u64> {
    use objc2_foundation::{
        NSArray, NSNumber, NSString, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey,
    };
    // It may not be there yet.
    let there = folder.ancestors().find(|f| f.is_dir())?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(there.to_str()?));
    // SAFETY: a constant of macOS.
    let key = unsafe { NSURLVolumeAvailableCapacityForImportantUsageKey };
    let found = url
        .resourceValuesForKeys_error(&NSArray::from_slice(&[key]))
        .ok()?;
    let bytes = found.objectForKey(key)?.downcast::<NSNumber>().ok()?;
    told(bytes.as_i64())
}
/// Some drives say 0 because macOS does not know it. One that is really full to the last byte says so when the first piece
/// is written.
fn told(free: i64) -> Option<u64> {
    u64::try_from(free).ok().filter(|&bytes| bytes > 0)
}
/// Refuses before the first piece is made: a disk that is full to the end also stops whatever else is being saved.
/// A new piece lies beside the old one for a moment, and some room is left for everybody else.
fn room_for(jobs: &[Job], free: Option<u64>) -> HostResult<()> {
    const GB: u64 = 1_000_000_000;
    let largest = jobs.iter().map(|j| j.size).max().unwrap_or(0);
    let needed = jobs.iter().map(|j| j.size).sum::<u64>() + largest + 5 * GB;
    match free {
        Some(free) if free < needed => Err(HostError(format!(
            "Not enough space on your Mac. Halo needs {} GB free, and you have {} GB.",
            needed.div_ceil(GB),
            free / GB
        ))),
        _ => Ok(()),
    }
}

fn rebuild(o: &Options, mut jobs: Vec<Job>, why: &str) -> HostResult<()> {
    use std::sync::Mutex;
    if jobs.is_empty() {
        return Ok(());
    }
    room_for(&jobs, free(&o.folders.private))?;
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
    // The same six parts take 69 s with three, 41 to 44 with six; nine are no faster (work/reports/106).
    let workers = jobs.len().min(6);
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
    // Side by side: the first start of a new version reads every file in full.
    let look = |game: &'static Game| -> HostResult<Result<bool, Selection>> {
        let all = parts(o, game)?;
        let seen = seen(o, game, &want);
        if let Some((own, _)) = known(o, game, &all, &want, &seen) {
            return Ok(Ok(own));
        }
        let selected = select(o, game, &all, &want, &seen)?;
        keep(&seen);
        Ok(Err(selected))
    };
    for (&game, found) in games.iter().zip(at_once(games, look)) {
        let selected = match found? {
            Ok(own) => {
                if own {
                    private.push(folder(o, game));
                }
                continue;
            }
            Err(selected) => selected,
        };
        if selected.own {
            private.push(folder(o, game));
        }
        if !selected.jobs.is_empty() && why.is_empty() {
            why = selected.why;
        }
        jobs.extend(selected.jobs);
    }
    let built = !jobs.is_empty();
    rebuild(o, jobs, &why)?;
    *PRIVATE.lock().unwrap() = private;
    if built {
        // Read once here, or each of the processes that look the pipelines up would read all of it.
        for game in games {
            confirmed(o, game)?;
        }
    }
    Ok(())
}

/// What `work` gives for each of them, in their order, each on a thread of its own.
pub fn at_once<T: Copy + Send, R: Send>(all: &[T], work: impl Fn(T) -> R + Sync) -> Vec<R> {
    let work = &work;
    std::thread::scope(|scope| {
        let threads: Vec<_> = (all.iter())
            .map(|&one| scope.spawn(move || work(one)))
            .collect();
        let end = |t: std::thread::ScopedJoinHandle<R>| match t.join() {
            Ok(done) => done,
            Err(why) => std::panic::resume_unwind(why),
        };
        threads.into_iter().map(end).collect()
    })
}

/// The game's archives with their packages, and what is known of its files.
type Ready = (Vec<(Confirmed, Sealed)>, Seen);

fn confirmed(o: &Options, game: &'static Game) -> HostResult<Ready> {
    let all = parts(o, game)?;
    let want = Wanted::new()?;
    let seen = seen(o, game, &want);
    if let Some((own, ready)) = known(o, game, &all, &want, &seen) {
        if own {
            uses_own(folder(o, game));
        }
        let ready = ready.into_iter().zip(&all);
        let ready = ready.map(|(c, p)| Ok((c, package(p, &seen)?)));
        return Ok((ready.collect::<HostResult<_>>()?, seen));
    }
    let selected = select(o, game, &all, &want, &seen)?;
    if !selected.jobs.is_empty() && ahead::is_shut() {
        // It would write for a match that nobody may play. Play starts it in the ordinary way, and that one does.
        return Err(HostError(format!(
            "graphics have to be built: {}",
            selected.why
        )));
    }
    rebuild(o, selected.jobs, &selected.why)?;
    if selected.own {
        uses_own(folder(o, game));
    }
    let ready = selected
        .ready
        .into_iter()
        .zip(all)
        .map(|((ready, package), p)| {
            let c = match ready {
                Some(c) => c,
                None => Confirmed::seen(&p.own, package.digest, &want.os, game.stamped, &seen)
                    .map_err(metal)?,
            };
            Ok((c, package))
        })
        .collect::<HostResult<_>>();
    keep(&seen);
    Ok((ready?, seen))
}

/// The table of where each pipeline is, as the app came with it. Without one, or with one that is damaged or belongs to
/// other files, it is made from the packages, which were confirmed: nothing is missing then, it only takes longer.
fn index(
    o: &Options,
    game: &Game,
    ready: &[(Confirmed, Sealed)],
    seen: &Seen,
) -> HostResult<Index> {
    let file = folder(o, game).join(index::FILE);
    let packages = || ready.iter().map(|(_, package)| package);
    let why = match Index::open(&file, seen) {
        Ok(index) if index.fits(packages()) => {
            keep(seen);
            return Ok(index);
        }
        Ok(_) => format!("{}: belongs to other files", file.display()),
        Err(why) => why,
    };
    note(&format!("the table of pipelines is made anew: {why}"));
    Index::of(&packages().collect::<Vec<_>>()).map_err(metal)
}

/// `hn-app index FOLDER`: writes that table for the game whose pipelines are in this folder. For packing the app.
pub fn write_index(folder: &Path) -> HostResult<()> {
    let mut packages = vec![];
    for (_, root) in roots(folder) {
        for (_, package) in folder::parts(&root).map_err(metal)? {
            packages.push(Sealed::open(&package, &Seen::default()).map_err(metal)?);
        }
    }
    let index = Index::of(&packages.iter().collect::<Vec<_>>()).map_err(metal)?;
    let file = folder.join(index::FILE);
    std::fs::write(&file, index.bytes())
        .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    println!(
        "{}: {} pipelines, {} different, {} packages, {} bytes",
        file.display(),
        index.listed(),
        index.len(),
        packages.len(),
        index.bytes().len()
    );
    Ok(())
}
/// Without the note the next start only takes longer. A full disk is no reason to stop this one.
fn keep(seen: &Seen) {
    // `open` does it when somebody plays.
    if ahead::is_shut() {
        return;
    }
    if let Err(e) = seen.keep() {
        note(&format!("the graphics files are read again next time: {e}"));
    }
}

/// The first one in a process who asks macOS for the graphics chip waits 37 ms. This lets a thread be the first, while the
/// engine's own files are read.
pub fn wake_metal() {
    // Without it whoever asks next is the first, and has the error too.
    let _ = std::thread::Builder::new().spawn(|| hn_metal::device().map(drop));
}

/// The game's pipelines for the match the options name. The files are opened, and what the map is known to draw with (or
/// all of a small game's) is taken out, on threads of their own: the engine can start meanwhile, and whoever asks for a
/// pipeline that is not there yet waits for it. If something is missing or cannot be opened, the program ends by itself with
/// the reason. [`Archive::when_there`] tells when everything is there; `began` is for the note.
pub fn open(o: &Options, game: &'static Game, began: Instant) -> HostResult<&'static Archive> {
    let own = drawn::file(
        &o.folders.private.join("Pipelines").join(game.id),
        o.start.map,
    );
    let known = [drawn::file(&folder(o, game), o.start.map), own.clone()];
    let known = drawn::read(&known, MOST_AHEAD);
    let device = hn_metal::device().map_err(metal)?;
    let (ready, seen) = confirmed(o, game)?;
    let index = index(o, game, &ready, &seen)?;
    let archive = Archive::begin(&device, ready, index, Some(&known)).map_err(metal)?;
    let archive: &'static Archive = Box::leak(Box::new(archive));
    if !archive.takes_all() {
        // Kept until somebody plays: the engine asks for some while it loads.
        let (tell, late) = channel();
        archive.tell_of_late_ones(move |mark| {
            let _ = tell.send(mark);
        });
        // The list only makes the next start faster. A full disk is no reason to stop this one.
        ahead::when_played(move || {
            let notes = Notes::open(&own).and_then(|notes| {
                let write = move || late.into_iter().for_each(|mark| notes.add(mark));
                let thread = std::thread::Builder::new().name("late pipelines".into());
                thread.spawn(write).map_err(|e| e.to_string())
            });
            if let Err(e) = notes {
                note(&format!("the pipelines of this map are not noted: {e}"));
            }
        });
    }
    // What was read in full for a match that waited. Otherwise it is written down by now.
    ahead::when_played(move || keep(&seen));
    let map = o.start.map;
    archive.when_there(move || {
        archive.require_all();
        note(&format!(
            "{} pipelines ready, 0 missing, {} taken out for map {map}, {} ms",
            archive.listed_count(),
            archive.ahead(),
            began.elapsed().as_millis()
        ));
    });
    let open = move || {
        if let Err(why) = archive.open_rest() {
            let _ = writeln!(std::io::stderr(), "stopped: {why}");
            stop(1, "the graphics files cannot be opened");
        }
    };
    let thread = std::thread::Builder::new().name("graphics files".into());
    thread.spawn(open).map_err(failed)?;
    Ok(archive)
}

/// Comes back when everything is there: for a match that waits, which only counts as loaded then.
pub fn wait_for(archive: &Archive) {
    let (tell, told) = std::sync::mpsc::channel();
    archive.when_there(move || {
        let _ = tell.send(());
    });
    // If it cannot be opened, the program ends.
    let _ = told.recv();
}

/// The game's packages for the warm-up, which reads what they say. No archive is opened.
pub fn described(o: &Options, game: &'static Game) -> HostResult<Archive> {
    let device = hn_metal::device().map_err(metal)?;
    let (ready, seen) = confirmed(o, game)?;
    let index = index(o, game, &ready, &seen)?;
    Archive::begin(&device, ready, index, Some(&Default::default())).map_err(metal)
}

/// One archive of a game: `halo1:7`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    game: &'static str,
    part: usize,
}
impl std::fmt::Display for Piece {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.game, self.part)
    }
}
impl std::str::FromStr for Piece {
    type Err = HostError;
    fn from_str(word: &str) -> HostResult<Self> {
        let bad = || HostError(format!("{word} is no part of a game"));
        let (game, part) = word.split_once(':').ok_or_else(bad)?;
        Ok(Self {
            game: crate::games::by_id(game)?.id,
            part: part.parse().map_err(|_| bad())?,
        })
    }
}

/// Every archive of these games, in at most `heaps` heaps with about as many pipelines each.
pub fn heaps(o: &Options, games: &[&'static Game], heaps: usize) -> HostResult<Vec<Vec<Piece>>> {
    let mut all = vec![];
    for &game in games {
        for (part, (_, package)) in confirmed(o, game)?.0.iter().enumerate() {
            let count = package.count().map_err(metal)?.0;
            let game = game.id;
            all.push((count, Piece { game, part }));
        }
    }
    Ok(even(all, heaps))
}
fn even(mut all: Vec<(usize, Piece)>, heaps: usize) -> Vec<Vec<Piece>> {
    all.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let mut made = vec![(0, vec![]); heaps.clamp(1, all.len().max(1))];
    for (count, piece) in all {
        if let Some(least) = made.iter_mut().min_by_key(|(sum, _)| *sum) {
            least.0 += count;
            least.1.push(piece);
        }
    }
    let made = made.into_iter().map(|(_, pieces)| pieces);
    made.filter(|pieces| !pieces.is_empty()).collect()
}

/// Takes every pipeline out of these archives once, and stops if one is missing. For a process of its own: the driver
/// counts all that a process ever took out, and gets slower the more it was.
pub fn look_up(o: &Options, pieces: &[Piece]) -> HostResult<()> {
    let device = hn_metal::device().map_err(metal)?;
    let mut games: Vec<&str> = pieces.iter().map(|p| p.game).collect();
    games.sort_unstable();
    games.dedup();
    for id in games {
        let mut all: Vec<_> = (confirmed(o, crate::games::by_id(id)?)?.0.into_iter())
            .map(Some)
            .collect();
        for piece in pieces.iter().filter(|p| p.game == id) {
            let one = all.get_mut(piece.part).and_then(Option::take);
            let one = one.ok_or_else(|| HostError(format!("there is no {piece}")))?;
            let index = Index::of(&[&one.1]).map_err(metal)?;
            let archive = Archive::begin(&device, vec![one], index, None).map_err(metal)?;
            archive.open_files().map_err(metal)?;
            // One after the other: on three threads each look takes almost twice as long.
            let there = archive.try_all().map_err(metal)?;
            note(&format!("{piece}: {there} pipelines, all in the archive"));
        }
    }
    Ok(())
}

/// Goes up when the warm-up does more than before, so that a Mac that has done the old one does the new one too.
const WARM_UP: u32 = 5;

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
    use hn_shaders::{package::Package, sha256::sha256};
    use std::fs;

    #[test]
    fn every_archive_is_in_one_heap_and_the_heaps_are_even() {
        let piece = |part| Piece {
            game: "halo1",
            part,
        };
        let counts = [10, 6000, 5990, 3000, 2990, 20];
        let all: Vec<_> = counts.into_iter().zip((0..).map(piece)).collect();
        for heaps in 1..9 {
            let made = even(all.clone(), heaps);
            assert_eq!(made.len(), heaps.min(6));
            let mut there: Vec<_> = made.iter().flatten().map(|p| p.part).collect();
            there.sort_unstable();
            assert_eq!(there, [0, 1, 2, 3, 4, 5]);
        }
        let sums: Vec<usize> = (even(all, 3).iter())
            .map(|heap| heap.iter().map(|p| counts[p.part]).sum())
            .collect();
        assert_eq!(sums, [6000, 6010, 6000]);
        assert!(even(vec![], 3).is_empty());
        assert_eq!(piece(7).to_string().parse::<Piece>().unwrap(), piece(7));
        assert!("halo1".parse::<Piece>().is_err() && "halo9:1".parse::<Piece>().is_err());
    }

    #[test]
    fn a_disk_without_room_is_not_filled_to_the_end() {
        let job = |size| Job {
            engine: "halo4",
            part: 0,
            count: 1,
            size,
        };
        // Two and one GB to make, two for the largest once more, and five to spare.
        let jobs = [job(2_000_000_000), job(1_000_000_000)];
        let refused = room_for(&jobs, Some(9_900_000_000)).err().unwrap().0;
        assert!(
            refused.contains("10 GB") && refused.contains("9 GB"),
            "{refused}"
        );
        assert!(room_for(&jobs, Some(10_000_000_000)).is_ok());
        // A drive whose room macOS does not know says 0. That refused the graphics for good.
        assert_eq!([told(0), told(-1), told(5)], [None, None, Some(5)]);
        // Nothing is refused because macOS did not say.
        assert!(room_for(&jobs, None).is_ok());
        let here = free(&std::env::temp_dir().join("not there yet")).unwrap();
        assert!(here > 1_000_000_000, "{here}");
    }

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
            key: want.key(game, package.digest),
            archive: "a.mtl4archive".into(),
            checksum: sha256(b"good"),
            pipelines: 0,
        };
        stamp.write(&dir).unwrap();
        let file = stamp.archive_path(&dir);
        fs::write(&file, b"good").unwrap();
        let all = parts(&o, game).unwrap();
        let plan = || select(&o, game, &all, &want, &Seen::default()).unwrap();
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
            select(&o, game, &all, &want, &Seen::default())
                .err()
                .unwrap()
                .0
                .contains("Copy the app again")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// One archive that the app came with, and its folders.
    fn one_archive(name: &str) -> (PathBuf, Options, &'static Game, Wanted, PathBuf) {
        let root = std::env::temp_dir().join(format!("hn-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut o = Options::read(&["--game".into(), "/g".into()]).unwrap();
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
        let stamp = Stamp {
            key: want.key(game, package.digest),
            archive: "a.mtl4archive".into(),
            checksum: sha256(b"good"),
            pipelines: 0,
        };
        stamp.write(&dir).unwrap();
        let file = stamp.archive_path(&dir);
        fs::write(&file, b"good").unwrap();
        (root, o, game, want, file)
    }
    /// How a start sees the game: nothing to read, or so many archives to build again.
    fn start(o: &Options, game: &Game, want: &Wanted) -> Result<(), usize> {
        let (all, seen) = (parts(o, game).unwrap(), seen(o, game, want));
        if known(o, game, &all, want, &seen).is_some() {
            return Ok(());
        }
        let found = select(o, game, &all, want, &seen).unwrap();
        seen.keep().unwrap();
        Err(found.jobs.len())
    }

    #[test]
    fn a_file_changed_under_the_same_size_and_date_is_built_again() {
        let (root, o, game, want, file) = one_archive("same-date");
        assert_eq!(
            start(&o, game, &want),
            Err(0),
            "read in full the first time"
        );
        assert_eq!(start(&o, game, &want), Ok(()), "and not the second time");
        let date = fs::metadata(&file).unwrap().modified().unwrap();
        fs::write(&file, b"bad!").unwrap();
        let changed = fs::File::options().write(true).open(&file).unwrap();
        changed.set_modified(date).unwrap();
        drop(changed);
        let now = fs::metadata(&file).unwrap();
        assert_eq!((now.len(), now.modified().unwrap()), (4, date));
        assert_eq!(start(&o, game, &want), Err(1), "it has to be built again");
        fs::remove_dir_all(&root).unwrap();
    }

    /// The disk gives back other bytes, and nobody has written anything: no look at the file can show that. Here the note
    /// is made to know the damaged file.
    #[test]
    fn a_file_that_rots_on_the_disk_is_found_after_a_match_stopped() {
        let (root, o, game, want, file) = one_archive("rotten");
        assert_eq!(start(&o, game, &want), Err(0));
        fs::write(&file, b"bad!").unwrap();
        let note = seen(&o, game, &want);
        note.note(&file, Seen::before(&file), sha256(b"good"));
        note.keep().unwrap();
        assert_eq!(start(&o, game, &want), Ok(()), "nobody can see it yet");
        read_again(&o.folders.private, game.id);
        assert_eq!(start(&o, game, &want), Err(1), "it has to be built again");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_worker_that_fails_says_why() {
        let job = Job {
            engine: "halo4",
            part: 3,
            count: 2,
            size: 0,
        };
        let run = |words: &str| {
            let mut done = 0;
            let result = follow(Command::new("/bin/sh").args(["-c", words]), &job, |n| {
                done += n
            });
            (done, result.err().map(|e| e.0))
        };
        let built = |n| format!("echo '{}'; ", Report::Built(n).to_line());
        // More than a pipe holds comes before the reason.
        let many = "i=0; while [ $i -lt 3000 ]; do echo a line that takes some room $i >&2; i=$((i+1)); done; ";
        let why = "echo 'stopped: the archive: No space left on device' >&2; exit 1";
        let (done, error) = run(&format!("{}{many}{why}", built(1)));
        assert_eq!(done, 1);
        assert_eq!(
            error.unwrap(),
            "halo4 part 3: the archive: No space left on device"
        );
        // One that says nothing, and one that is fine but talks.
        assert!(run("exit 7").1.unwrap().contains("exit status: 7"));
        assert_eq!(run(&format!("echo hm >&2; {}", built(2))), (2, None));
    }

    /// Halo 1 and 2 in the app: only `played` is there. Halo 3's archives stand alone, others have both.
    #[test]
    fn a_game_may_have_only_the_second_folder() {
        let root = std::env::temp_dir().join(format!("hn-only-played-{}", std::process::id()));
        let played = root.join("played");
        let own = |all: HostResult<Vec<Part>>| -> Vec<String> {
            let name = |p: Part| p.own.file_name().unwrap().to_string_lossy().into_owned();
            all.unwrap().into_iter().map(name).collect()
        };
        let mut o = Options::read(&["--game".into(), "/g".into()]).unwrap();
        o.folders.archive = root.clone();
        o.folders.private = root.join("private");
        let game = crate::games::by_id("halo2").unwrap();
        // Neither: an error, as before, not a game without a single pipeline.
        fs::create_dir(&root).unwrap();
        assert!(parts(&o, game).is_err());
        fs::create_dir(&played).unwrap();
        assert!(parts(&o, game).is_err());
        fs::write(played.join("draw.package"), b"").unwrap();
        assert_eq!(own(parts(&o, game)), ["1-00"]);
        fs::write(root.join("old.package"), b"").unwrap();
        assert_eq!(own(parts(&o, game)), ["0-00", "1-00"]);
        fs::remove_dir_all(&played).unwrap();
        assert_eq!(own(parts(&o, game)), ["0-00"]);
        fs::remove_dir_all(&root).unwrap();
    }

    /// The app is packed with a table for each game. A match takes that one, and makes it anew when it is not there, damaged
    /// or another game's: it never stops because of it, and never uses a wrong one.
    #[test]
    fn a_table_that_does_not_fit_is_made_anew() {
        let (root, o, game, _, _) = one_archive("table");
        let shipped = &o.folders.archive;
        let file = shipped.join(index::FILE);
        let seen = Seen::default();
        let package = || Sealed::open(&shipped.join("test.package"), &seen).unwrap();
        let want = Wanted::new().unwrap();
        let ready = || {
            let stamp = Stamp {
                key: want.key(game, package().digest),
                archive: "a.mtl4archive".into(),
                checksum: sha256(b"good"),
                pipelines: 0,
            };
            stamp.write(&shipped.join("archive")).unwrap();
            confirmed(&o, game).unwrap().0
        };
        let ready = ready();
        let right = Index::of(&[&package()]).unwrap().bytes().to_vec();
        let used = || index(&o, game, &ready, &seen).unwrap().bytes().to_vec();
        assert!(!file.exists() && used() == right);
        write_index(shipped).unwrap();
        assert!(fs::read(&file).unwrap() == right && used() == right);
        assert!(seen.sum(&file).is_some(), "it is not summed up again");
        let mut bad = right.clone();
        *bad.last_mut().unwrap() ^= 1;
        let other = Index::of(&[&package(), &package()]).unwrap();
        for wrong in [&bad[..], other.bytes(), b""] {
            fs::remove_file(&file).unwrap();
            fs::write(&file, wrong).unwrap();
            assert!(used() == right);
        }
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
                key: want.key(game, package.digest),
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
        assert_eq!(confirmed(&o, game).unwrap().0.len(), 1);
        assert!(noted() == 0 && names(&shipped));
        // The app's is damaged, which its stamp does not show.
        fs::write(shipped.archive_path(&part.shipped), b"damaged").unwrap();
        assert!(names(&shipped));
        for _ in 0..2 {
            assert_eq!(confirmed(&o, game).unwrap().0.len(), 1);
            assert!(noted() == 1 && names(&own));
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
