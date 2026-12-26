//! Waits until Apple's driver has finished what the warm-up set off. It goes on compiling in the background for up to
//! half a minute on a first start, and stores each program a moment later; nothing tells when it is done. What can be seen
//! is the file it stores them in.
use objc2_foundation::NSBundle;
use std::{
    ffi::CStr,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

/// This long without a new program, and it is done.
const QUIET: Duration = Duration::from_millis(1500);
/// Never longer than this: a menu that does not open would be worse.
const LONGEST: Duration = Duration::from_secs(120);

/// Where Metal keeps this program's own compiled code.
fn cache() -> Option<PathBuf> {
    let mut path = [0; libc::PATH_MAX as usize];
    // SAFETY: a buffer of the length given; the answer ends with a zero.
    let folder = unsafe {
        let n = libc::confstr(
            libc::_CS_DARWIN_USER_CACHE_DIR,
            path.as_mut_ptr(),
            path.len(),
        );
        (n > 0 && n <= path.len()).then(|| CStr::from_ptr(path.as_ptr()))?
    };
    let name = match NSBundle::mainBundle().bundleIdentifier() {
        Some(name) => name.to_string(),
        None => std::env::current_exe().ok()?.file_name()?.to_str()?.into(),
    };
    let folder = PathBuf::from(std::ffi::OsStr::from_bytes(folder.to_bytes()));
    Some(folder.join(name).join("com.apple.metal"))
}

/// Size and time of every file in there.
fn look() -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut found = vec![];
    let mut folders: Vec<PathBuf> = cache().into_iter().collect();
    while let Some(folder) = folders.pop() {
        for item in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match item.metadata() {
                Ok(meta) if meta.is_dir() => folders.push(item.path()),
                Ok(meta) => found.push((item.path(), meta.len(), meta.modified().ok())),
                Err(_) => {}
            }
        }
    }
    found.sort();
    found
}

/// Has the driver kept anything of this program? macOS may clear it away.
pub fn keeps_something() -> bool {
    look().iter().any(|(_, size, _)| *size > 0)
}

/// Gives how long it took.
pub fn wait() -> Duration {
    let began = Instant::now();
    let (mut seen, mut since) = (look(), began);
    while since.elapsed() < QUIET && began.elapsed() < LONGEST {
        std::thread::sleep(Duration::from_millis(50));
        let now = look();
        if now != seen {
            (seen, since) = (now, Instant::now());
        }
    }
    began.elapsed()
}
