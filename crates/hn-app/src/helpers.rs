//! The programs that get the graphics ready are this one again, up to three deep. None of them outlives the app, however
//! it ends, and two starts never prepare side by side: Metal keeps a file for each process, and a match then finds only
//! a part of its programs (docs/tried.md).
use hn_abi::{HostError, HostResult, stop};
use std::{
    fs::File, os::fd::AsRawFd, path::Path, process::Command, sync::OnceLock, time::Duration,
};

/// Who a helper works for: the number of that process.
const WORKS_FOR: &str = "HN_WORKS_FOR";
/// How often a helper looks whether it still has somebody to work for.
const LOOK: Duration = Duration::from_millis(200);

/// Makes `command` a helper of this process, for [`end_with_parent`].
pub fn mine(command: &mut Command) -> &mut Command {
    command.env(WORKS_FOR, std::process::id().to_string())
}

/// The process that this one works for, if it was started by [`mine`].
fn parent() -> Option<libc::pid_t> {
    static PARENT: OnceLock<Option<libc::pid_t>> = OnceLock::new();
    *PARENT.get_or_init(|| std::env::var(WORKS_FOR).ok()?.parse().ok())
}
/// Whoever started this process with [`mine`] is gone.
pub fn is_orphan() -> bool {
    // SAFETY: asks for a number. macOS gives an orphan to process 1.
    parent().is_some_and(|parent| unsafe { libc::getppid() } != parent)
}

/// First thing in a helper: it ends as soon as the one that started it is gone, also when that one was ended by force.
/// A program that was not started by [`mine`] goes on.
pub fn end_with_parent() {
    if parent().is_none() {
        return;
    }
    std::thread::spawn(|| {
        while !is_orphan() {
            std::thread::sleep(LOOK);
        }
        stop(1, "whoever this was prepared for is gone")
    });
}

/// From here on what this program prints goes nowhere. `println!` ends a program when the reader of a pipe is gone.
pub fn say_to_nobody() {
    if let Ok(nowhere) = File::options().write(true).open("/dev/null") {
        // SAFETY: both are open files of this process.
        unsafe { libc::dup2(nowhere.as_raw_fd(), libc::STDOUT_FILENO) };
    }
}

/// Waits until no other copy of the app gets ready in this private folder. What that one has finished is not done
/// again. Holds until the file is dropped or this process ends; its helpers do not have it.
pub fn alone(private: &Path) -> HostResult<File> {
    let path = private.join("Getting ready.lock");
    let named = |e: std::io::Error| HostError(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(private).map_err(named)?;
    let file = hn_menu::lock_file(&path).map_err(named)?;
    file.lock().map_err(named)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
        time::Instant,
    };

    fn lives(pid: libc::pid_t) -> bool {
        // SAFETY: signal 0 only asks whether there is such a process.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Not a test: what the next one starts.
    #[test]
    #[ignore = "a helper for a_helper_ends_when_the_app_is_ended_by_force"]
    fn a_long_job() {
        end_with_parent();
        std::thread::sleep(Duration::from_secs(20));
    }

    /// Not a test either: a match, as far as its words go.
    #[test]
    #[ignore = "a helper for a_match_leaves_in_order_when_the_menu_is_gone"]
    fn a_match_that_talks() {
        let began = Instant::now();
        while !is_orphan() && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        say_to_nobody();
        for n in 0..100 {
            println!("[app] {n} steps");
        }
        std::fs::write(std::env::var("HN_LEFT").unwrap(), "in order").unwrap();
    }
    /// A shell stands for the app: it starts a helper, tells its number, and waits.
    fn app(helper: &str, talks: &str) -> std::process::Child {
        let words = format!(
            r#"{WORKS_FOR}=$$ "$0" --exact helpers::tests::{helper} --ignored --nocapture {talks} & echo $!; wait"#
        );
        Command::new("/bin/sh")
            .args(["-c", &words])
            .arg(std::env::current_exe().unwrap())
            .env("HN_LEFT", left(helper))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }
    fn left(helper: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("hn-{helper}-{}", std::process::id()))
    }

    #[test]
    fn a_match_leaves_in_order_when_the_menu_is_gone() {
        let mut app = app("a_match_that_talks", "2>/dev/null");
        std::thread::sleep(Duration::from_secs(1));
        app.kill().unwrap();
        app.wait().unwrap();
        // Nobody reads its words from here on.
        drop(app.stdout.take());
        let file = left("a_match_that_talks");
        let gone = Instant::now();
        while !file.exists() && gone.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "in order");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_helper_ends_when_the_app_is_ended_by_force() {
        let mut app = app("a_long_job", ">/dev/null 2>&1");
        let mut line = String::new();
        BufReader::new(app.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let helper = line.trim().parse().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert!(lives(helper), "it has somebody to work for");
        app.kill().unwrap();
        app.wait().unwrap();
        let gone = Instant::now();
        while lives(helper) && gone.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!lives(helper), "it works on for nobody");
    }

    #[test]
    fn the_lock_never_empties_what_is_there_under_its_name() {
        let folder = std::env::temp_dir().join(format!("hn-alone-link-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (lock, save) = (folder.join("Getting ready.lock"), folder.join("a.save"));
        std::fs::write(&save, "a checkpoint").unwrap();
        std::os::unix::fs::symlink(&save, &lock).unwrap();
        assert!(alone(&folder).is_err(), "it went through a link");
        assert_eq!(std::fs::read(&save).unwrap(), b"a checkpoint");
        // The same file under a second name is no link. It may lock it, and leaves it as it is.
        std::fs::remove_file(&lock).unwrap();
        std::fs::hard_link(&save, &lock).unwrap();
        drop(alone(&folder).unwrap());
        assert_eq!(std::fs::read(&save).unwrap(), b"a checkpoint");
        // A link to nowhere makes no file there.
        std::fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(folder.join("elsewhere"), &lock).unwrap();
        assert!(alone(&folder).is_err());
        assert!(!folder.join("elsewhere").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn two_starts_get_ready_one_after_the_other() {
        let folder = std::env::temp_dir().join(format!("hn-alone-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = alone(&folder).unwrap();
        // A helper that is still there does not keep the place.
        let mut helper = Command::new("/bin/sleep").arg("20").spawn().unwrap();
        std::thread::scope(|scope| {
            let second = scope.spawn(|| alone(&folder).map(|_| Instant::now()));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!second.is_finished(), "both at once");
            let done = Instant::now();
            drop(first);
            assert!(second.join().unwrap().unwrap() >= done);
        });
        helper.kill().unwrap();
        helper.wait().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}
