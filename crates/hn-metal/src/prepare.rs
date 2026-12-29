//! The prepare step: compiles every pipeline of the package for this Mac's GPU and saves the result.
//!
//! This is the only file with a compiler in it, and `checks/P1.6.zsh` looks that it stays so. It works in a process of
//! its own ([`ensure`]) that ends before play begins. A process is one or the other: once an archive was opened to play
//! from, [`build`] stops the program, and the other way round.
use crate::{
    Device, Res,
    describe::{Descriptor, Libraries, describe},
    file_url, gpu_name, say,
    stamp::{self, Key, Stamp},
};
use hn_abi::loud_stop;
use hn_shaders::{
    package::{Entry, Package},
    sha256,
};
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_metal::*;
use std::{
    fs,
    path::Path,
    process::Command,
    sync::atomic::{AtomicU8, Ordering},
};

static ROLE: AtomicU8 = AtomicU8::new(0);
const PLAYS: u8 = 1;
const PREPARES: u8 = 2;

fn take_role(role: u8, words: &str) {
    if let Err(other) = ROLE.compare_exchange(0, role, Ordering::AcqRel, Ordering::Acquire)
        && other != role
    {
        loud_stop(words);
    }
}

/// From here on this process cannot compile.
pub(crate) fn now_playing() {
    take_role(PLAYS, "playing in the process that compiled the pipelines");
}

type Saver = Retained<Obj<dyn MTL4PipelineDataSetSerializer>>;

/// Compiles everything with one compiler whose results are captured as `what`. One after the other: given all 391 at
/// once, a capturing compiler of macOS 27.3 reads bad memory on its own threads (work/reports/15).
fn capture(
    device: &Device,
    package: &Package,
    entries: &[&Entry],
    what: MTL4PipelineDataSetSerializerConfiguration,
    progress: &mut dyn FnMut(usize, usize),
) -> Res<Saver> {
    take_role(PREPARES, "compiling pipelines in the process that plays");
    let libraries = Libraries::open(device, package)?;
    let d = MTL4PipelineDataSetSerializerDescriptor::new();
    d.setConfiguration(what);
    let saver = device.newPipelineDataSetSerializerWithDescriptor(&d);
    let d = MTL4CompilerDescriptor::new();
    d.setPipelineDataSetSerializer(Some(&saver));
    let compiler = device
        .newCompilerWithDescriptor_error(&d)
        .map_err(|e| say(&e))?;
    let mut failed = vec![];
    for (i, entry) in entries.iter().enumerate() {
        let made = match describe(entry, |f| libraries.get(f))? {
            Descriptor::Compute(d) => compiler
                .newComputePipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                .map(drop),
            Descriptor::Render(d) => compiler
                .newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&d, None)
                .map(drop),
        };
        if let Err(e) = made {
            failed.push(format!("{}: {}", entry.names.join(", "), say(&e)));
        }
        progress(i + 1, entries.len());
    }
    if failed.is_empty() {
        return Ok(saver);
    }
    Err(format!(
        "{} of {} pipelines do not compile:\n  {}",
        failed.len(),
        entries.len(),
        failed.join("\n  ")
    ))
}

/// Gives a finished archive its name and stamp and makes it the one that counts. The old one stays until the new stamp is
/// in place, so a power cut leaves a whole one.
pub fn install(dir: &Path, new: &Path, key: Key, pipelines: usize) -> Res<Stamp> {
    publish(dir, new, key, pipelines, sha256::file(new)?)
}

pub fn install_verified(
    dir: &Path,
    new: &Path,
    key: Key,
    pipelines: usize,
    checksum: sha256::Digest,
) -> Res<Stamp> {
    sha256::confirm_file(new, checksum)?;
    publish(dir, new, key, pipelines, checksum)
}

fn publish(
    dir: &Path,
    new: &Path,
    key: Key,
    pipelines: usize,
    checksum: sha256::Digest,
) -> Res<Stamp> {
    let named = |e: std::io::Error| format!("{}: {e}", dir.display());
    // One at a time in this folder: another copy of the app clears away what no stamp names yet. Until the end of this
    // function.
    let turn = fs::File::open(dir).map_err(named)?;
    turn.lock().map_err(named)?;
    let stamp = Stamp {
        key,
        archive: format!("pipelines-{checksum}.mtl4archive"),
        checksum,
        pipelines,
    };
    fs::File::open(new)
        .and_then(|f| f.sync_all())
        .map_err(named)?;
    fs::rename(new, stamp.archive_path(dir)).map_err(named)?;
    stamp.write(dir)?;
    // Behind a link the older ones may be somebody else's: this folder, or the one with all games' in it.
    if dir.is_symlink() || dir.parent().is_some_and(Path::is_symlink) {
        return Ok(stamp);
    }
    for file in fs::read_dir(dir).map_err(named)? {
        let file = file.map_err(named)?;
        let name = file.file_name();
        let name = name.to_string_lossy();
        let ours = (is_archive(&name) || is_stale_candidate(&name))
            && file.file_type().map_err(named)?.is_file();
        if ours && name != stamp.archive {
            fs::remove_file(file.path()).map_err(named)?;
        }
    }
    Ok(stamp)
}

/// True for exactly the names that [`publish`] gives.
fn is_archive(name: &str) -> bool {
    name.strip_prefix("pipelines-")
        .and_then(|s| s.strip_suffix(".mtl4archive"))
        .is_some_and(|sum| sha256::Digest::parse(sum).is_some_and(|d| d.to_string() == sum))
}

/// True for legacy `new.mtl4archive` or a `new-<pid>.mtl4archive` whose creator process has exited.
fn is_stale_candidate(name: &str) -> bool {
    if name == "new.mtl4archive" {
        return true;
    }
    let Some(pid) = name
        .strip_prefix("new-")
        .and_then(|s| s.strip_suffix(".mtl4archive"))
        .and_then(|s| s.parse::<libc::pid_t>().ok())
        .filter(|&p| p > 0)
    else {
        return false;
    };
    // SAFETY: `kill(pid, 0)` only checks whether the process exists and sends no signal.
    let alive = unsafe { libc::kill(pid, 0) } == 0
        || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    !alive
}

/// Compiles these pipelines and installs the archive in `dir`. For the full list, give all of the package's entries.
pub fn build(
    dir: &Path,
    device: &Device,
    package: &Package,
    entries: &[&Entry],
    app: &str,
    progress: &mut dyn FnMut(usize, usize),
) -> Res<Stamp> {
    let new = candidate(dir, device, package, entries, progress)?;
    let key = Key {
        os: stamp::os_build()?,
        gpu: gpu_name(device),
        package: package.digest,
        app: app.into(),
    };
    install(dir, &new, key, entries.len())
}

/// Compile without publishing. The app starts a fresh process to verify every
/// pipeline before installing the result, so the compiler cannot mask a miss.
pub fn candidate_path(dir: &Path) -> std::path::PathBuf {
    dir.join(format!("new-{}.mtl4archive", std::process::id()))
}

pub fn candidate(
    dir: &Path,
    device: &Device,
    package: &Package,
    entries: &[&Entry],
    progress: &mut dyn FnMut(usize, usize),
) -> Res<std::path::PathBuf> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let new = candidate_path(dir);
    // Also a link to nowhere, or the archive would be written there.
    if new.symlink_metadata().is_ok() {
        fs::remove_file(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    }
    let what = MTL4PipelineDataSetSerializerConfiguration::CaptureBinaries;
    let saver = capture(device, package, entries, what, progress)?;
    let url = file_url(&new)?;
    if let Err(e) = saver.serializeAsArchiveAndFlushToURL_error(&url) {
        let _ = fs::remove_file(&new);
        return Err(format!("the archive: {}", say(&e)));
    }
    Ok(new)
}

/// Before the menu, in the process that will play: has the archive built if it is not right for this Mac, exactly once,
/// by a process of its own. `prepare` is this program again with the arguments that make it call [`build`]. Returns why
/// it was needed, or `None`.
pub fn ensure(
    dir: &Path,
    key: &Key,
    prepare: &mut Command,
    tell: &mut dyn FnMut(&str),
) -> Res<Option<String>> {
    let Some(why) = stamp::why_rebuild(dir, key) else {
        return Ok(None);
    };
    tell(&why);
    let status = prepare
        .status()
        .map_err(|e| format!("the prepare step does not start: {e}"))?;
    if !status.success() {
        return Err(format!("the prepare step failed: {status}"));
    }
    match stamp::why_rebuild(dir, key) {
        None => Ok(Some(why)),
        Some(still) => Err(format!("prepared, but still not right: {still}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_candidate_keeps_live_sibling_processes() {
        assert!(is_stale_candidate("new.mtl4archive"));
        assert!(!is_stale_candidate(&format!(
            "new-{}.mtl4archive",
            std::process::id()
        )));
        assert!(is_stale_candidate("new-99999999.mtl4archive"));
        assert!(!is_stale_candidate("pipelines-abc.mtl4archive"));
    }

    #[test]
    fn only_our_own_archives_are_cleared_away() {
        let root = std::env::temp_dir().join(format!("hn-clear-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (dir, theirs) = (root.join("ours"), root.join("theirs"));
        let old = |of: &[u8]| format!("pipelines-{}.mtl4archive", sha256::sha256(of));
        for folder in [&dir, &theirs] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join(old(b"old")), "old").unwrap();
        }
        let key = Key {
            os: "26C91".into(),
            gpu: "gpu".into(),
            package: sha256::sha256(b"package"),
            app: "app".into(),
        };
        let put = |dir: &Path| {
            fs::write(dir.join("new"), "new").unwrap();
            install(dir, &dir.join("new"), key.clone(), 1).unwrap();
            assert_eq!(stamp::why_rebuild(dir, &key), None);
        };
        // A name that is only like ours, and a link that has ours.
        let link = dir.join(old(b"link"));
        std::os::unix::fs::symlink("../theirs", &link).unwrap();
        fs::write(dir.join("pipelines-of-mine.mtl4archive"), "x").unwrap();
        put(&dir);
        assert!(!dir.join(old(b"old")).exists(), "the old one takes room");
        assert!(dir.join("pipelines-of-mine.mtl4archive").exists());
        assert!(link.is_symlink());
        // The folder itself is a link to another one, such as that of the app.
        let linked = root.join("linked");
        std::os::unix::fs::symlink("theirs", &linked).unwrap();
        put(&linked);
        assert!(theirs.join(old(b"old")).exists(), "it is not ours");
        // The folder with every game's is one.
        let all = root.join("all");
        std::os::unix::fs::symlink(".", &all).unwrap();
        put(&all.join("theirs"));
        assert!(theirs.join(old(b"old")).exists(), "it is not ours");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_copies_of_the_app_finish_the_same_piece_at_once() {
        let dir = std::env::temp_dir().join(format!("hn-publish-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let key = Key {
            os: "26C91".into(),
            gpu: "gpu".into(),
            package: sha256::sha256(b"package"),
            app: "app".into(),
        };
        std::thread::scope(|scope| {
            for copy in ["one", "two"] {
                let (dir, key) = (&dir, &key);
                scope.spawn(move || {
                    let new = dir.join(format!("made by {copy}"));
                    for round in 0..200 {
                        fs::write(&new, format!("{copy} {round}")).unwrap();
                        install(dir, &new, key.clone(), 1).unwrap();
                    }
                });
            }
        });
        assert_eq!(stamp::why_rebuild(&dir, &key), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
