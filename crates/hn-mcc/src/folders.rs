//! Where a match may read and write. The game sees `C:\Couch\`, as in today's app. We keep that in one private folder,
//! which can never be one of Halo Couch's: those hold the player's saves.
use crate::ahead::Aside;
use hn_abi::{HostError, HostResult};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// What the game calls the private folder.
pub const DRIVE: &str = r"C:\Couch\";
/// The largest rule or layout file.
const LARGEST_ASSET: u64 = 4 << 20;
/// Whoever has one of these beside or above it is Halo Couch, or a copy of it. A link counts even when it leads nowhere:
/// The player's saves stay there after the app itself has moved.
const HALO_COUCH: &str = "Halo Couch.app";

#[derive(Clone, Debug)]
pub struct Folders {
    /// Both without symbolic links.
    private: PathBuf,
    game: PathBuf,
    /// Until somebody presses Play, what the game writes goes here instead.
    aside: Option<Arc<Aside>>,
}

fn refuse<T>(why: impl Into<String>) -> HostResult<T> {
    Err(HostError(why.into()))
}

/// A file name inside the game's folder, as today's host allows it.
pub fn valid_asset(path: &str) -> bool {
    !path.is_empty()
        && path.len() < 210
        && !path.starts_with('/')
        && !path.contains("..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_ -()./".contains(&b))
}

impl Folders {
    /// `private` is made if it is not there. `game` is the collection's own folder, which is only ever read.
    pub fn open(private: &Path, game: &Path) -> HostResult<Self> {
        let failed = |path: &Path, e: io::Error| HostError(format!("{}: {e}", path.display()));
        let game = game.canonicalize().map_err(|e| failed(game, e))?;
        if !private.is_absolute() || private.components().any(|c| c == Component::ParentDir) {
            return refuse("the private folder needs a full path");
        }
        // Checked before anything is made, and through every symbolic link.
        let resolved = resolve(private).map_err(|e| failed(private, e))?;
        if resolved.starts_with(&game) || game.starts_with(&resolved) {
            return refuse("the private folder and the game's folder are inside each other");
        }
        if let Some(theirs) = resolved
            .ancestors()
            .find(|folder| folder.join(HALO_COUCH).symlink_metadata().is_ok())
        {
            return refuse(format!(
                "{} is inside Halo Couch's folder {}",
                resolved.display(),
                theirs.display()
            ));
        }
        fs::create_dir_all(&resolved).map_err(|e| failed(&resolved, e))?;
        Ok(Self {
            private: resolved,
            game,
            aside: None,
        })
    }
    /// The same, for a match that nobody has asked for yet: the game finds what is in the private folder and changes a
    /// copy of it, until [`Aside::move_in`].
    pub fn aside(self, aside: Arc<Aside>) -> Self {
        Self {
            aside: Some(aside),
            ..self
        }
    }
    /// Where the game's own files are now.
    fn root(&self) -> &Path {
        match &self.aside {
            Some(aside) if !aside.is_over() => aside.root(),
            _ => &self.private,
        }
    }

    pub fn private(&self) -> &Path {
        &self.private
    }
    pub fn game(&self) -> &Path {
        &self.game
    }

    /// The place on this Mac for a path the game was given. For hn-win32: everything the game opens below [`DRIVE`]
    /// goes through this.
    pub fn on_this_mac(&self, windows: &str) -> HostResult<PathBuf> {
        Self::below(self.root(), windows)
    }
    fn below(root: &Path, windows: &str) -> HostResult<PathBuf> {
        let below = windows
            .get(..DRIVE.len())
            .filter(|start| start.replace('/', "\\").eq_ignore_ascii_case(DRIVE))
            .map(|_| &windows[DRIVE.len()..]);
        let Some(below) = below else {
            return refuse(format!("{windows} is outside {DRIVE}"));
        };
        let mut path = root.to_owned();
        for part in below.split(['\\', '/']).filter(|p| !p.is_empty()) {
            if matches!(part, "." | "..") || part.contains([':', '\0']) {
                return refuse(format!("{windows} is not a plain path"));
            }
            path.push(part);
        }
        // A symbolic link must not lead out.
        match resolve(&path) {
            Ok(real) if real.starts_with(root) => Ok(path),
            Ok(_) => refuse(format!("{windows} leads out of the private folder")),
            Err(e) => refuse(format!("{windows}: {e}")),
        }
    }

    /// The folder for one kind of the engine's own files: saves, films, screenshots and so on. Made if needed.
    pub(crate) fn kind(&self, engine: &str, kind: i32) -> HostResult<String> {
        let windows = format!("{DRIVE}{engine}-{kind}\\");
        let path = self.on_this_mac(&windows)?;
        fs::create_dir_all(&path).map_err(|e| HostError(format!("{}: {e}", path.display())))?;
        Ok(windows)
    }

    /// A rule or layout file of the game.
    pub(crate) fn asset(&self, engine: &str, name: &str) -> HostResult<Vec<u8>> {
        if !valid_asset(name) {
            return refuse(format!("{name:?} is not a file name of the game"));
        }
        read(&self.game.join(engine).join(name))
    }

    /// A layout that was saved before.
    pub(crate) fn creation(&self, name: &str) -> HostResult<Vec<u8>> {
        read(&Self::below(&self.private, &format!("{DRIVE}{name}"))?)
    }

    /// Keeps a new Forge layout. It appears in one step, and one that is there already always wins.
    pub(crate) fn save_creation(&self, name: &str, bytes: &[u8]) -> HostResult<()> {
        let path = Self::below(&self.private, &format!("{DRIVE}{name}"))?;
        let part = path.with_extension("mvar.part");
        let write = || -> io::Result<()> {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            let mut out = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&part)?;
            let written = out
                .write_all(bytes)
                .and_then(|()| out.sync_all())
                // Unlike a rename, a second name is refused if the file exists.
                .and_then(|()| fs::hard_link(&part, &path));
            fs::remove_file(&part)?;
            written
        };
        write().map_err(|e| HostError(format!("{}: {e}", path.display())))
    }
}

fn read(path: &Path) -> HostResult<Vec<u8>> {
    let failed = |e| HostError(format!("{}: {e}", path.display()));
    let meta = fs::metadata(path).map_err(failed)?;
    if !meta.is_file() || !(1..=LARGEST_ASSET).contains(&meta.len()) {
        return refuse(format!("{} is not a file of the game", path.display()));
    }
    fs::read(path).map_err(failed)
}

/// The path without symbolic links, whose last parts may not exist yet.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // A link to nowhere: following it later would make a file somewhere else.
            if path.is_symlink() {
                return Err(e);
            }
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(resolve(parent)?.join(name)),
                _ => Err(e),
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hn-mcc-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("game/engine")).unwrap();
            Self(path.canonicalize().unwrap())
        }
        fn open(&self) -> Folders {
            Folders::open(&self.0.join("private"), &self.0.join("game")).unwrap()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn halo_couch_and_the_game_are_refused() {
        let s = Scratch::new("refused");
        let game = s.0.join("game");
        fs::create_dir_all(s.0.join("halo/Halo Couch.app")).unwrap();
        fs::create_dir_all(s.0.join("halo/runtime/Players")).unwrap();
        symlink(s.0.join("halo/runtime"), s.0.join("harmless")).unwrap();
        for bad in [
            "halo",
            "halo/runtime",
            "halo/runtime/new",
            "harmless",
            "harmless/new/deeper",
            "game",
            "game/engine/saves",
            "",
        ] {
            assert!(Folders::open(&s.0.join(bad), &game).is_err(), "{bad}");
        }
        assert!(Folders::open(Path::new("relative"), &game).is_err());
        assert!(Folders::open(&s.0.join("a/../halo/runtime"), &game).is_err());
        assert!(!s.0.join("halo/runtime/new").exists(), "nothing was made");
        assert!(!s.0.join("halo/runtime/new/deeper").exists());
        s.open();
    }

    #[test]
    fn a_halo_couch_link_that_leads_nowhere_still_protects_the_saves() {
        let s = Scratch::new("broken-link");
        let game = s.0.join("game");
        fs::create_dir_all(s.0.join("halo/runtime")).unwrap();
        let couch = s.0.join("halo/Halo Couch.app");
        symlink(s.0.join("gone/Halo Couch.app"), &couch).unwrap();
        assert!(couch.is_symlink() && !couch.exists());
        for bad in ["halo", "halo/runtime", "halo/runtime/new"] {
            assert!(Folders::open(&s.0.join(bad), &game).is_err(), "{bad}");
        }
        assert!(!s.0.join("halo/runtime/new").exists(), "nothing was made");
        s.open();
    }

    #[test]
    fn the_game_stays_in_the_private_folder() {
        let s = Scratch::new("inside");
        let f = s.open();
        symlink(&s.0, f.private().join("out")).unwrap();
        symlink(s.0.join("nowhere"), f.private().join("dangling")).unwrap();
        for bad in [
            r"C:\Windows\x",
            r"D:\Couch\x",
            r"C:\Couch\..\x",
            r"C:\Couch\a\..\..\x",
            r"C:\Couch\a:b",
            r"C:\Couch\out\x",
            r"C:\Couch\dangling",
            r"C:\Couch",
            "",
        ] {
            assert!(f.on_this_mac(bad).is_err(), "{bad}");
        }
        assert_eq!(
            f.on_this_mac(r"c:\couch\engine-3\sub/x.sav").unwrap(),
            f.private().join("engine-3/sub/x.sav")
        );
        assert_eq!(f.kind("engine", 7).unwrap(), r"C:\Couch\engine-7\");
        assert!(f.private().join("engine-7").is_dir());
    }

    #[test]
    fn assets_are_plain_names_of_ordinary_files() {
        let s = Scratch::new("assets");
        let f = s.open();
        fs::write(s.0.join("game/engine/a (1).bin"), "x").unwrap();
        fs::write(s.0.join("game/engine/empty.bin"), "").unwrap();
        assert_eq!(f.asset("engine", "a (1).bin").unwrap(), b"x");
        for bad in [
            "",
            "/etc/hosts",
            "../x",
            "a\\b",
            "empty.bin",
            "missing",
            ".",
        ] {
            assert!(f.asset("engine", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_saved_layout_never_replaces_another() {
        let s = Scratch::new("saves");
        let f = s.open();
        f.save_creation("Creations/a.mvar", b"first").unwrap();
        assert!(f.save_creation("Creations/a.mvar", b"second").is_err());
        assert_eq!(f.creation("Creations/a.mvar").unwrap(), b"first");
        assert_eq!(
            fs::read_dir(f.private().join("Creations")).unwrap().count(),
            1
        );
    }
}
