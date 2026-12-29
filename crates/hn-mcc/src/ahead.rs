//! A match that is loaded before anybody has pressed Play. It must be as if it had never been when nobody does, and the
//! same match as always when somebody does. Two things see to that:
//!
//! * **The gate.** The engine tells its host that play begins (`stage 1`), before its first step. [`pass`] holds that call
//!   until [`open`]. The thread has the turn, so no other thread of the game runs either: no step, no picture, no sound.
//!   The clocks of the game stand still too, so nothing in it can tell how long that was.
//! * **The aside.** Engines write while they load: a film, a checkpoint file, their settings. [`Aside`] is a copy of the
//!   folders that they write in, below the private folder. The copy takes no room, as APFS shares the bytes. At the gate
//!   each of them changes places with the real one, in one step; nobody presses Play, and the copy is thrown away.
use hn_abi::{HostError, HostResult};
use std::{
    ffi::CString,
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, symlink},
    },
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicI64, Ordering::*},
    },
};

type Then = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Gate {
    shut: bool,
    standing: bool,
    /// Stops the game's clocks, and lets them go on.
    clocks: Option<fn(bool)>,
    /// Run by the engine's thread as it goes through, with the turn.
    then: Option<Then>,
    /// Run on a thread of their own once somebody has pressed Play.
    played: Vec<Then>,
}
static GATE: Mutex<Gate> = Mutex::new(Gate {
    shut: false,
    standing: false,
    clocks: None,
    then: None,
    played: vec![],
});
static OPENED: Condvar = Condvar::new();
/// How long the game stood still, in counts of its `QueryPerformanceCounter`.
static STOOD: AtomicI64 = AtomicI64::new(0);
/// For [`crate::frame_time`], which reads the Mac's clock itself.
pub(crate) fn stood() -> i64 {
    STOOD.load(Relaxed)
}

fn gate() -> MutexGuard<'static, Gate> {
    GATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Before the match starts. `clocks` stops the clocks of the game while it waits here. `then` runs once, before the first
/// step of play: right when the gate is reached if it is open by then. The thread has the turn, for both.
pub fn shut(clocks: fn(bool), then: impl FnOnce() + Send + 'static) {
    let mut gate = gate();
    (gate.shut, gate.clocks) = (true, Some(clocks));
    gate.then = Some(Box::new(then));
}
/// Somebody has pressed Play.
pub fn open() {
    let mut gate = gate();
    gate.shut = false;
    let played = std::mem::take(&mut gate.played);
    drop(gate);
    OPENED.notify_all();
    // Notes, which only make a later start faster: they hold nobody up, and one without them is no fault.
    let _ = std::thread::Builder::new()
        .name("notes of a played match".into())
        .spawn(|| played.into_iter().for_each(|then| then()));
}
/// For what is written down beside a match: at once if somebody plays it, or else when somebody does. Never for a match
/// that nobody plays.
pub fn when_played(then: impl FnOnce() + Send + 'static) {
    let mut gate = gate();
    if gate.shut {
        gate.played.push(Box::new(then));
        return;
    }
    drop(gate);
    then();
}
/// Nobody has pressed Play yet, so nothing may be left in the private folder.
pub fn is_shut() -> bool {
    gate().shut
}
/// The match is loaded and waits.
pub fn is_standing() -> bool {
    gate().standing
}

/// The engine says that play begins.
pub(crate) fn pass() {
    let mut gate = gate();
    let Some(then) = gate.then.take() else {
        return;
    };
    if gate.shut {
        let clocks = gate.clocks.unwrap_or(|_| {});
        clocks(true);
        let before = crate::frame_time::ticks();
        gate.standing = true;
        while gate.shut {
            gate = OPENED.wait(gate).unwrap_or_else(PoisonError::into_inner);
        }
        gate.standing = false;
        STOOD.fetch_add(crate::frame_time::ticks() - before, Relaxed);
        clocks(false);
    }
    drop(gate);
    then();
}

/// What the aside is called in the private folder. The lobby makes it, keeps the match's log in it, and removes it.
pub const ASIDE: &str = "Loaded ahead";
/// In the aside while its folders change places. If it is still there afterwards, not everything went where it belongs, and
/// the player's own folders may lie in the aside.
const HALF_MOVED: &str = "Half moved";
/// Such an aside is kept under this name in the private folder, for good.
pub const KEPT: &str = "Kept from a match";

/// For the lobby, when no match is there: removes the aside. One with something of the player's in it is never removed; it
/// is kept, and its new place is the answer.
pub fn clear(private: &Path) -> io::Result<Option<PathBuf>> {
    let root = private.join(ASIDE);
    // Never through a link.
    if !fs::symlink_metadata(&root).is_ok_and(|there| there.is_dir()) {
        return Ok(None);
    }
    match fs::symlink_metadata(root.join(HALF_MOVED)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::remove_dir_all(&root)?;
            return Ok(None);
        }
        // Also when nobody can tell.
        _ => {}
    }
    for n in 1..1000 {
        let kept = private.join(format!("{KEPT} {n}"));
        match rename(&root, &kept, false) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done.map(|()| Some(kept)),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Shared by all engines.
const SHARED: [&str; 2] = ["Windows", "Sound settings"];

/// A file as it was: name, length, when it was changed, and which one it is.
type Listing = Vec<(PathBuf, u64, (i64, i64), u64)>;

/// Everything below `folder`, itself included. `None`: it is not there. A link anywhere in it is refused, because a copy
/// of a link leads to the real file.
fn list(folder: &Path) -> io::Result<Option<Listing>> {
    fn walk(at: &Path, all: &mut Listing) -> io::Result<()> {
        let there = fs::symlink_metadata(at)?;
        if there.is_symlink() {
            return Err(io::Error::other(format!("{} is a link", at.display())));
        }
        if !there.is_dir() {
            let when = (there.mtime(), there.mtime_nsec());
            all.push((at.to_owned(), there.len(), when, there.ino()));
            return Ok(());
        }
        // When a folder was changed says nothing that its files do not say.
        all.push((at.to_owned(), 0, (0, 0), there.ino()));
        for item in fs::read_dir(at)? {
            walk(&item?.path(), all)?;
        }
        Ok(())
    }
    let mut all = vec![];
    match walk(folder, &mut all) {
        Ok(()) => {
            all.sort();
            Ok(Some(all))
        }
        // The folder itself. A file that goes away meanwhile is a change, and no reason to say that nothing is there.
        Err(e) if e.kind() == io::ErrorKind::NotFound && all.is_empty() => Ok(None),
        Err(e) => Err(e),
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(from)?.is_dir() {
        // Shares the bytes, and keeps the dates.
        return clone_file(from, to);
    }
    fs::create_dir(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        copy(&item.path(), &to.join(item.file_name()))?;
    }
    Ok(())
}
fn text(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}
fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    /// `sys/clonefile.h`: a link is not followed.
    const NO_FOLLOW: u32 = 1;
    let (from, to) = (text(from)?, text(to)?);
    // SAFETY: two C strings.
    match unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), NO_FOLLOW) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
/// `renamex_np` with `RENAME_SWAP`, or with `RENAME_EXCL`, which writes over nothing.
fn rename(from: &Path, to: &Path, swap: bool) -> io::Result<()> {
    let how = if swap {
        libc::RENAME_SWAP
    } else {
        libc::RENAME_EXCL
    };
    let (from, to) = (text(from)?, text(to)?);
    // SAFETY: two C strings.
    match unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), how) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// See the top of this file.
#[derive(Debug)]
pub struct Aside {
    private: PathBuf,
    root: PathBuf,
    /// The engine's folder in the collection, by which its own folders are named: `halo3-2`.
    engine: String,
    /// The real folders and the files the match goes on from, as they were when they were copied or read.
    before: Vec<(PathBuf, Option<Listing>)>,
    over: AtomicBool,
}

impl Aside {
    /// `private` and `root` exist, and `root` lies directly in `private`. `read`: files that the match reads and nobody
    /// may have changed when it is played, such as the saved game it goes on from.
    pub fn new(private: &Path, engine: &str, read: &[PathBuf]) -> HostResult<Self> {
        let failed = |e: io::Error| HostError(format!("{ASIDE}: {e}"));
        let private = private.canonicalize().map_err(failed)?;
        let root = private.join(ASIDE);
        if !fs::symlink_metadata(&root).map_err(failed)?.is_dir() {
            return Err(HostError(format!("{} is no folder", root.display())));
        }
        let mut this = Self {
            private,
            root,
            engine: engine.into(),
            before: vec![],
            over: AtomicBool::new(false),
        };
        for name in this.names(&this.private).map_err(failed)? {
            let real = this.private.join(&name);
            let there = list(&real).map_err(failed)?;
            copy(&real, &this.root.join(&name)).map_err(failed)?;
            this.before.push((real, there));
        }
        for file in read {
            let there = list(file).map_err(failed)?;
            this.before.push((file.clone(), there));
        }
        // What was copied while somebody changed it is no copy.
        match this.is_still_true() {
            true => Ok(this),
            false => Err(HostError(format!("{ASIDE}: the files are changing"))),
        }
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    /// The real folders have their places again.
    pub(crate) fn is_over(&self) -> bool {
        self.over.load(Acquire)
    }

    /// Is this a folder that the engine writes in by itself? No other may ever change places, the saved games least of all.
    fn is_the_engines(&self, name: &str) -> bool {
        let number = name
            .strip_prefix(self.engine.as_str())
            .and_then(|rest| rest.strip_prefix('-'));
        let is_number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        SHARED.contains(&name) || number.is_some_and(is_number)
    }
    fn names(&self, below: &Path) -> io::Result<Vec<String>> {
        let mut all = vec![];
        for item in fs::read_dir(below)? {
            let name = item?.file_name().to_string_lossy().into_owned();
            if self.is_the_engines(&name) {
                all.push(name);
            }
        }
        all.sort();
        Ok(all)
    }

    /// Nobody has changed the real files since they were copied.
    pub fn is_still_true(&self) -> bool {
        let same = |(at, before): &(PathBuf, Option<Listing>)| {
            list(at).is_ok_and(|now| now.as_ref() == before.as_ref())
        };
        // Nor is there a new folder.
        let known = |name: &String| {
            let real = self.private.join(name);
            self.before.iter().any(|(at, _)| *at == real)
        };
        self.before.iter().all(same)
            && self
                .names(&self.private)
                .is_ok_and(|names| names.iter().all(known))
    }

    /// Somebody plays: every folder changes places with the real one. With the turn, so that the game opens no file
    /// meanwhile. Files that are open stay open. After a mistake everything is as it was, or [`clear`] keeps the rest.
    pub fn move_in(&self) -> HostResult<()> {
        self.move_in_by(rename)
    }
    fn move_in_by(&self, rename: impl Fn(&Path, &Path, bool) -> io::Result<()>) -> HostResult<()> {
        let failed = |e: io::Error| HostError(format!("{ASIDE}: {e}"));
        if !self.is_still_true() {
            return Err(HostError(format!("{ASIDE}: a file was changed meanwhile")));
        }
        let names = self.names(&self.root).map_err(failed)?;
        // First of all: whatever ends this in the middle, the lobby knows.
        let mark = self.root.join(HALF_MOVED);
        fs::File::create_new(&mark).map_err(failed)?;
        let mut done: Vec<(PathBuf, PathBuf, bool)> = vec![];
        let mut step = |from: PathBuf, to: PathBuf, swap: bool| {
            rename(&from, &to, swap)?;
            done.push((from, to, swap));
            io::Result::Ok(())
        };
        let all = || {
            let mut moved = vec![];
            for name in names {
                let (ours, real) = (self.root.join(&name), self.private.join(&name));
                let there = real.symlink_metadata().is_ok();
                step(ours.clone(), real.clone(), there)?;
                moved.push((ours, real, there));
            }
            self.over.store(true, Release);
            // Some paths were looked up before this, by a thread that opens a file without the turn, or are kept with an
            // open file. They lead to the real folders from here on. The old folders stay beside, for the lobby to remove.
            for (ours, real, there) in moved {
                let link = ours.with_extension("link");
                symlink(&real, &link)?;
                step(link, ours, there)?;
            }
            Ok(())
        };
        if let Err(e) = all() {
            self.over.store(false, Release);
            // Backwards, and no further than it goes: each step needs the ones after it undone.
            let mut back = done.iter().rev();
            if back.all(|(from, to, swap)| rename(to, from, *swap).is_ok()) {
                let _ = fs::remove_file(&mark);
                return Err(failed(e));
            }
            return Err(HostError(format!(
                "{ASIDE}: {e}, and not everything went back: nothing of it is thrown away"
            )));
        }
        // If it stays, more is kept than has to be.
        let _ = fs::remove_file(&mark);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Folders;
    use std::sync::Arc;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hn-ahead-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("game")).unwrap();
            fs::create_dir_all(path.join("private").join(ASIDE)).unwrap();
            let this = Self(path.canonicalize().unwrap());
            this.write("Saved games/halo3-70.save", "the player's");
            this.write("halo3-2/autosave/old.film", "old film");
            this.write("halo3-1/preferences.dat", "as he likes it");
            this.write("halo3odst-2/autosave/other.film", "another game's");
            this.write("Windows/registry.txt", "R");
            this
        }
        fn private(&self) -> PathBuf {
            self.0.join("private")
        }
        fn write(&self, name: &str, what: &str) {
            let file = self.private().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, what).unwrap();
        }
        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.private().join(name)).unwrap_or_default()
        }
        /// Everything in the private folder but the aside.
        fn all(&self) -> Listing {
            let mut all = list(&self.private()).unwrap().unwrap();
            all.retain(|(path, ..)| !path.starts_with(self.private().join(ASIDE)));
            all
        }
        /// Which files lie below, wherever they are, without the links among them.
        fn files(below: &Path) -> Vec<(u64, (i64, i64), u64)> {
            let mut all = vec![];
            for item in fs::read_dir(below).unwrap() {
                let path = item.unwrap().path();
                let there = path.symlink_metadata().unwrap();
                if there.is_dir() {
                    all.extend(Self::files(&path));
                } else if there.is_file() {
                    all.push((
                        there.len(),
                        (there.mtime(), there.mtime_nsec()),
                        there.ino(),
                    ));
                }
            }
            all
        }
        fn aside(&self) -> (Folders, Arc<Aside>) {
            let aside = Arc::new(Aside::new(&self.private(), "halo3", &[]).unwrap());
            let folders = Folders::open(&self.private(), &self.0.join("game")).unwrap();
            (folders.aside(aside.clone()), aside)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    /// What an engine does while it loads.
    fn load(folders: &Folders) {
        let place = |name: &str| folders.on_this_mac(&format!(r"C:\Couch\{name}")).unwrap();
        assert_eq!(
            fs::read(place(r"halo3-2\autosave\old.film")).unwrap(),
            b"old film"
        );
        fs::remove_file(place(r"halo3-2\autosave\old.film")).unwrap();
        fs::write(place(r"halo3-2\autosave\new.film"), "begun").unwrap();
        fs::write(place(r"halo3-1\preferences.dat"), "changed").unwrap();
        folders.kind("halo3", 7).unwrap();
        fs::write(place(r"halo3-7\new"), "new").unwrap();
    }

    #[test]
    fn a_match_that_nobody_played_leaves_nothing_behind() {
        let s = Scratch::new("nothing");
        let before = s.all();
        let (folders, aside) = s.aside();
        load(&folders);
        assert_eq!(s.all(), before);
        assert!(aside.is_still_true());
        fs::remove_dir_all(s.private().join(ASIDE)).unwrap();
        assert_eq!(s.all(), before);
    }

    /// Whichever step fails: either everything is as it was, or what is left over is kept with all that was the player's.
    #[test]
    fn a_step_that_fails_throws_nothing_of_the_players_away() {
        use std::cell::Cell;
        let fails = |at: usize, for_good: bool| {
            let s = Scratch::new(&format!("fails-{at}-{for_good}"));
            let before = s.all();
            let (folders, aside) = s.aside();
            load(&folders);
            let steps = Cell::new(0);
            let done = aside.move_in_by(|from, to, swap| {
                steps.set(steps.get() + 1);
                match steps.get() == at || for_good && steps.get() > at {
                    true => Err(io::Error::other("a disk that fails")),
                    false => rename(from, to, swap),
                }
            });
            if done.is_ok() {
                assert_eq!(clear(&s.private()).unwrap(), None);
                return false;
            }
            assert!(!aside.is_over());
            let kept = clear(&s.private()).unwrap();
            assert!(!s.private().join(ASIDE).exists());
            if !for_good || at == 1 {
                assert_eq!((s.all(), kept), (before, None), "step {at}");
                return true;
            }
            let kept = kept.expect("it is thrown away");
            assert!(kept.starts_with(s.private()) && kept.is_dir());
            // The very same files, wherever they are. Only a folder has no time.
            let now = Scratch::files(&s.private());
            for (path, size, when, id) in before.iter().filter(|(_, _, when, _)| *when != (0, 0)) {
                let there = now.contains(&(*size, *when, *id));
                assert!(there, "step {at}: {}", path.display());
            }
            true
        };
        for for_good in [false, true] {
            let steps = (1..100).take_while(|&at| fails(at, for_good)).count();
            assert!(steps >= 6, "{steps} steps, with the links");
        }
    }

    #[test]
    fn a_match_that_is_played_has_changed_what_it_always_changes() {
        use std::io::Write;
        let s = Scratch::new("played");
        let (folders, aside) = s.aside();
        load(&folders);
        let film = r"C:\Couch\halo3-2\autosave\new.film";
        let early = folders.on_this_mac(film).unwrap();
        let mut open = fs::File::options().append(true).open(&early).unwrap();
        aside.move_in().unwrap();
        // The film goes on in the file that was open, and by a path that was looked up before.
        open.write_all(b", played").unwrap();
        let mut again = fs::File::options().append(true).open(&early).unwrap();
        again.write_all(b", over").unwrap();
        assert_eq!(s.read("halo3-2/autosave/new.film"), "begun, played, over");
        assert_eq!(s.read("halo3-2/autosave/old.film"), "");
        assert_eq!(s.read("halo3-1/preferences.dat"), "changed");
        assert_eq!(s.read("halo3-7/new"), "new");
        let now = folders.on_this_mac(film).unwrap();
        assert!(now.starts_with(s.private().join("halo3-2")));
        fs::remove_dir_all(s.private().join(ASIDE)).unwrap();
        assert_eq!(s.read("halo3-2/autosave/new.film"), "begun, played, over");
        assert_eq!(s.read("Saved games/halo3-70.save"), "the player's");
        assert_eq!(s.read("halo3odst-2/autosave/other.film"), "another game's");
    }

    #[test]
    fn saved_games_never_change_places() {
        let s = Scratch::new("saves");
        let (_, aside) = s.aside();
        for name in ["Saved games", "Creations", "Lobby.json", "halo3odst-2"] {
            assert!(!aside.is_the_engines(name), "{name}");
        }
        let trap = s.private().join(ASIDE).join("Saved games");
        fs::create_dir(&trap).unwrap();
        aside.move_in().unwrap();
        assert_eq!(s.read("Saved games/halo3-70.save"), "the player's");
    }

    #[test]
    fn a_file_that_was_changed_meanwhile_wins() {
        for name in [
            "halo3-2/autosave/old.film",
            "halo3-2/autosave/one more",
            "halo3-9/new folder",
            "Windows/registry.txt",
        ] {
            let s = Scratch::new("changed");
            let (folders, aside) = s.aside();
            load(&folders);
            s.write(name, "changed by somebody else");
            let before = s.all();
            assert!(aside.move_in().is_err(), "{name}");
            assert_eq!(s.all(), before);
        }
        // The saved game it goes on from, too.
        let s = Scratch::new("changed-save");
        let save = s.private().join("Saved games/halo3-70.save");
        let aside = Aside::new(&s.private(), "halo3", &[save]).unwrap();
        assert!(aside.is_still_true());
        s.write("Saved games/halo3-70.save", "a newer one");
        assert!(!aside.is_still_true());
    }

    #[test]
    fn a_link_among_the_files_is_no_match_ahead() {
        let s = Scratch::new("link");
        symlink(s.0.join("game"), s.private().join("halo3-2/elsewhere")).unwrap();
        assert!(Aside::new(&s.private(), "halo3", &[]).is_err());
    }

    #[test]
    fn a_loaded_match_waits_at_the_gate_and_its_clocks_with_it() {
        use std::{sync::mpsc::channel, time::Duration};
        static STANDS: Mutex<Vec<bool>> = Mutex::new(vec![]);
        let clocks = |still| STANDS.lock().unwrap().push(still);
        let (told, heard) = channel();
        let again = told.clone();
        shut(clocks, move || told.send(1).unwrap());
        let engine = std::thread::spawn(pass);
        while !is_standing() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let (note, notes) = channel();
        let late = note.clone();
        when_played(move || note.send(1).unwrap());
        std::thread::sleep(Duration::from_millis(60));
        assert!(notes.try_recv().is_err(), "nobody plays it yet");
        assert!(!engine.is_finished() && heard.try_recv().is_err());
        assert_eq!(*STANDS.lock().unwrap(), [true]);
        open();
        engine.join().unwrap();
        assert_eq!(heard.recv().unwrap(), 1);
        assert_eq!(notes.recv().unwrap(), 1);
        when_played(move || late.send(2).unwrap());
        assert_eq!(notes.try_recv(), Ok(2), "it is played: at once");
        assert_eq!(*STANDS.lock().unwrap(), [true, false]);
        assert!(stood() >= 600_000, "{} counts of 100 ns", stood());
        // The engine says it more than once. Nobody waits then.
        pass();
        // Play was pressed while it still loaded: it goes straight through.
        shut(clocks, move || again.send(2).unwrap());
        open();
        pass();
        assert_eq!(heard.recv().unwrap(), 2);
        assert_eq!(STANDS.lock().unwrap().len(), 2, "it did not stand");
    }
}
