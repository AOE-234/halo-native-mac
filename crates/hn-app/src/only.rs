//! One lobby at a time for each private folder, whichever copy of the app it is. Two would each keep their own idea of the
//! settings, and two matches would write over each other's checkpoints.
//!
//! The first one has a lock on a file for as long as it lives. A second start finds that out, knocks, and ends as soon as
//! the first one has come to the front. If that one was just ending, the second one takes its place. Only the lobby itself
//! asks here: its match, the match it left, and the programs that get ready are this one too, and are no lobby.
use hn_abi::{HostError, HostResult};
use hn_menu::lock_file;
use std::{
    cell::Cell,
    fs::{File, TryLockError},
    io::{Read, Seek, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const NAME: &str = "Halo is open.lock";
/// The first one has this long to answer. It looks many times a second, but may be ending a helper.
pub const PATIENCE: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(30);
/// Behind a match the lobby has no place in the Dock, and is not in macOS's list either.
pub const NO_ANSWER: &str = "Halo is already open, but it isn’t responding. Press Option, Command, and Escape together, choose Halo Native, and click Force Quit. If it isn’t listed, or that doesn’t help, restart your Mac.";
/// Halo comes to the front at most this often, whoever knocks and whatever the disk does.
const EVERY: Duration = Duration::from_secs(2);

/// The file is as old as this while nobody has knocked: a knock is a new time, and the answer is the old one again.
fn nobody() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800)
}
fn time(file: &File) -> Option<SystemTime> {
    file.metadata().and_then(|m| m.modified()).ok()
}
fn has_knocked(file: &File) -> bool {
    time(file).is_some_and(|time| time != nobody())
}

/// Kept by the lobby. The next start is the first one again when this is gone.
pub struct Only {
    /// `None`: this folder knows no locks, and Halo opens all the same. Or the file has another name too: then it is locked
    /// like any other, but nothing is written into it.
    file: Option<File>,
    _locked: Option<File>,
    /// The file's time after the last answer. On a full disk that may not be the one it should have.
    seen: Cell<Option<SystemTime>>,
    answered: Cell<Option<Instant>>,
}
impl Only {
    fn new(file: Option<File>) -> Self {
        let this = Self {
            file,
            _locked: None,
            seen: Cell::default(),
            answered: Cell::default(),
        };
        this.tell(std::process::id());
        this
    }
    /// Is somebody opening Halo a second time?
    pub fn is_called(&self) -> bool {
        let time = self.file.as_ref().and_then(time);
        let rests = self.answered.get().is_some_and(|at| at.elapsed() < EVERY);
        time.is_some() && time != self.seen.get() && !rests
    }
    /// The program with this number has been brought to the front, or should be.
    pub fn answer(&self, who: u32) {
        self.tell(who);
        self.answered.set(Some(Instant::now()));
    }
    fn tell(&self, who: u32) {
        let Some(mut file) = self.file.as_ref() else {
            return;
        };
        let written = file
            .set_len(0)
            .and_then(|()| file.rewind())
            .and_then(|()| write!(file, "{who}"));
        // Also when there was no room for the number: the one who knocks only has to know that somebody heard it.
        let told = file.set_modified(nobody());
        if let Err(e) = written.and(told) {
            eprintln!("[lobby] {NAME}: {e}");
        }
        self.seen.set(time(file));
    }
}

/// For a start of the lobby. `None`: Halo was open already and has answered. `hand_over` was told which program has to
/// be in front now.
pub fn first(
    private: &Path,
    patience: Duration,
    hand_over: impl FnOnce(u32),
) -> HostResult<Option<Only>> {
    let without = |e: std::io::Error| {
        eprintln!("[lobby] {NAME}: {e}");
        Ok(Some(Only::new(None)))
    };
    let mut file = match lock_file(&private.join(NAME)) {
        Ok(file) => file,
        Err(e) => return without(e),
    };
    // What another name leads to may be somebody's save. It keeps every byte, and its time.
    let foreign = file.metadata().map_or(true, |m| m.nlink() != 1);
    let began = Instant::now();
    let (mut taken, mut asked) = (false, false);
    loop {
        match file.try_lock() {
            Ok(()) if foreign => {
                eprintln!("[lobby] {NAME} has another name too, so nothing is written into it");
                return Ok(Some(Only {
                    _locked: Some(file),
                    ..Only::new(None)
                }));
            }
            Ok(()) => {
                return Ok(Some(Only::new(Some(file))));
            }
            Err(TryLockError::WouldBlock) => taken = true,
            // Once the lock was seen taken, this is not just a folder that knows none.
            Err(TryLockError::Error(e)) if !taken => return without(e),
            Err(TryLockError::Error(_)) => {}
        }
        // Halo is open. If it cannot be called, this start ends all the same, unless that one was just ending.
        if !asked {
            asked = !foreign && file.set_modified(SystemTime::now()).is_ok();
        } else if !has_knocked(&file) {
            let mut who = String::new();
            let read = file.rewind().and_then(|()| file.read_to_string(&mut who));
            if let Some(who) = read.ok().and_then(|_| who.parse().ok()) {
                hand_over(who);
            }
            return Ok(None);
        }
        if began.elapsed() > patience {
            return Err(HostError(NO_ANSWER.into()));
        }
        std::thread::sleep(LOOK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        path::PathBuf,
        process::{Command, Stdio},
        thread::{scope, sleep},
    };

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hn-only-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn alone(folder: &Folder) -> Option<Only> {
        // Not at once: while another test starts a program, that has every open file for an instant, and the lock too.
        let soon = Duration::from_secs(5);
        first(&folder.0, soon, |_| panic!("nobody is there")).unwrap()
    }

    #[test]
    fn a_second_start_calls_the_first_one_and_ends() {
        let folder = Folder::new("second");
        let lobby = alone(&folder).unwrap();
        assert!(!lobby.is_called());
        // It has a match in front, so that one has to come.
        for front in [4711, std::process::id()] {
            scope(|scope| {
                let second = scope.spawn(|| {
                    let mut told = None;
                    let start = first(&folder.0, PATIENCE, |who| told = Some(who)).unwrap();
                    (start.is_none(), told)
                });
                while !lobby.is_called() {
                    assert!(!second.is_finished(), "it opened beside the first one");
                    sleep(Duration::from_millis(1));
                }
                lobby.answer(front);
                assert_eq!(second.join().unwrap(), (true, Some(front)));
            });
            assert!(!lobby.is_called(), "once for each start");
        }
    }

    /// A file that is open for reading only stands for a full disk: nothing can be written into it.
    #[test]
    fn a_full_disk_is_no_knock_and_a_knock_counts_once() {
        let folder = Folder::new("full");
        let path = folder.0.join(NAME);
        std::fs::write(&path, "4711").unwrap();
        let lobby = Only::new(Some(File::open(&path).unwrap()));
        assert!(!lobby.is_called(), "it calls itself");
        let knock = || {
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now()).unwrap();
        };
        knock();
        assert!(lobby.is_called());
        lobby.answer(1);
        assert!(!lobby.is_called());
        assert!(!has_knocked(&File::open(&path).unwrap()), "nobody hears it");
        // Somebody knocks all the time.
        knock();
        assert!(!lobby.is_called(), "again at once");
        sleep(EVERY);
        assert!(lobby.is_called(), "never again");
    }

    #[test]
    fn a_second_start_opens_when_the_first_one_was_just_ending() {
        let folder = Folder::new("ending");
        let lobby = alone(&folder).unwrap();
        scope(|scope| {
            let second = scope.spawn(|| first(&folder.0, PATIENCE, |_| panic!("it is gone")));
            while !lobby.is_called() {
                assert!(!second.is_finished(), "it opened beside the first one");
                sleep(Duration::from_millis(1));
            }
            drop(lobby);
            let second = second.join().unwrap().unwrap().unwrap();
            assert!(!second.is_called(), "its own knock");
        });
    }

    /// Not a test: the lobby that the next one ends by force.
    #[test]
    #[ignore = "a helper for a_lobby_that_was_ended_by_force_locks_nobody_out"]
    fn a_lobby() {
        let _only = first(
            Path::new(&std::env::var("HN_ONLY").unwrap()),
            PATIENCE,
            |_| (),
        );
        println!("open");
        sleep(Duration::from_secs(20));
    }
    #[test]
    fn a_lobby_that_was_ended_by_force_locks_nobody_out() {
        let folder = Folder::new("force");
        let mut lobby = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "only::tests::a_lobby",
                "--ignored",
                "--nocapture",
            ])
            .env("HN_ONLY", &folder.0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(lobby.stdout.take().unwrap()).lines();
        assert!(
            lines
                .map_while(Result::ok)
                .any(|line| line.contains("open"))
        );
        // It hangs: that is said, and nothing opens beside it.
        let why = first(&folder.0, Duration::from_millis(100), |_| ()).err();
        assert!(why.unwrap().0.contains("isn’t responding"));
        lobby.kill().unwrap();
        lobby.wait().unwrap();
        assert!(alone(&folder).unwrap().file.is_some());
    }

    #[test]
    fn matches_helpers_and_other_folders_are_no_second_lobby() {
        let (folder, other) = (Folder::new("mine"), Folder::new("other"));
        let lobby = alone(&folder).unwrap();
        // Getting ready has its own lock, and a test run its own folder.
        drop(crate::helpers::alone(&folder.0).unwrap());
        assert!(alone(&other).unwrap().file.is_some());
        // A match that the lobby has started goes on after it.
        let mut game = Command::new("/bin/sleep").arg("20").spawn().unwrap();
        drop(lobby);
        assert!(alone(&folder).unwrap().file.is_some());
        game.kill().unwrap();
        game.wait().unwrap();
    }

    /// A copy of the folder may have the same file under a second name.
    #[test]
    fn a_file_with_another_name_keeps_every_byte_and_still_lets_only_one_in() {
        let folder = Folder::new("hard-link");
        let save = folder.0.join("a.save");
        std::fs::write(&save, "a checkpoint").unwrap();
        let before = std::fs::metadata(&save).unwrap().modified().unwrap();
        std::fs::hard_link(&save, folder.0.join(NAME)).unwrap();
        let lobby = alone(&folder).unwrap();
        lobby.answer(1);
        let soon = Duration::from_millis(100);
        let second = first(&folder.0, soon, |_| panic!("nobody was called"));
        assert_eq!(second.err().unwrap().0, NO_ANSWER);
        assert_eq!(std::fs::read(&save).unwrap(), b"a checkpoint");
        let after = std::fs::metadata(&save).unwrap().modified().unwrap();
        assert_eq!(before, after);
        drop(lobby);
        assert!(alone(&folder).is_some(), "locked for ever");
    }

    #[test]
    fn a_folder_without_locks_opens_and_a_link_is_left_alone() {
        let folder = Folder::new("link");
        let save = folder.0.join("a.save");
        std::fs::write(&save, "a checkpoint").unwrap();
        std::os::unix::fs::symlink(&save, folder.0.join(NAME)).unwrap();
        let lobby = alone(&folder).unwrap();
        lobby.answer(1);
        assert!(!lobby.is_called());
        assert_eq!(std::fs::read(&save).unwrap(), b"a checkpoint");
    }
}
