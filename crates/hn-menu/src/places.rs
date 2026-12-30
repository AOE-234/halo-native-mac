//! The one private folder that belongs to this app. Forge maps, films and the menu's settings are looked for there and
//! nowhere else. Halo Couch's folders are refused, because they hold the player's saves; the game's folder is only read.
//! `hn-mcc`'s `Folders` has the same rules for the game itself.
use crate::{
    Creations, ENGINES, Ended, LaunchRequest, Layout, MatchPlan, Memory, Names, Options,
    Remembered, Since, clean, lock_file, memory::Preferences,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::CStr,
    fs::{self, TryLockError},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod films;
mod progress;
mod write;
pub use films::Film;
use films::films_in;
pub use progress::{Made, Progress};
pub(crate) use progress::{left_over_note, made, noted, of_mission};
use write::staged;
pub(crate) use write::{Part, real_folder, replace};

/// Whoever has one of these beside or above it is Halo Couch, or a copy of it.
const HALO_COUCH: &str = "Halo Couch.app";
const LOBBY: &str = "Lobby.json";
/// Who has a lock on this one may write [`LOBBY`].
const TURN: &str = "Settings.lock";
/// So long a program waits for that, and its picture with it.
const PATIENCE: Duration = Duration::from_millis(500);
/// The controllers that were used without a cable.
const CONTROLLERS: &str = "Controllers.json";
/// What the players are called. Not in [`LOBBY`], whose form older versions know.
const NAMES: &str = "Names.json";
/// What a match leaves for the lobby.
const LEFT: &str = "Seats.json";
/// The checkpoints that matches keep, `GAME-MAP.save`, each with what is known about it beside it, `GAME-MAP.json`.
const SAVES: &str = "Saved games";
/// Below it: those that made room for another match's, `GAME-MAP-DATE.save` and `.json`. See [`crate::Checkpoints`].
pub(crate) const OLDER: &str = "older";
/// Both folders without symbolic links.
#[derive(Clone, Debug)]
pub struct Places {
    private: PathBuf,
    game: PathBuf,
    /// There are settings that this run could not read. Nothing takes their place before they have another name.
    unread: Arc<AtomicBool>,
}

/// The path without symbolic links, whose last parts may not exist yet.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        // A link to nowhere: following it later would make a file somewhere else.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(resolve(parent)?.join(name)),
                _ => Err(e),
            }
        }
        other => other,
    }
}

/// Such as `Dec 24, 20:15:03`, in this Mac's time zone.
fn date(when: SystemTime) -> String {
    local_time(when, c"%b %e, %H:%M:%S").replace("  ", " ")
}
/// Such as `2026-12-24-201503`, for a file's name.
pub(crate) fn stamp(when: SystemTime) -> String {
    local_time(when, c"%Y-%m-%d-%H%M%S")
}
fn local_time(when: SystemTime, form: &CStr) -> String {
    let seconds = when
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as libc::time_t);
    let mut out = [0u8; 40];
    // SAFETY: plain numbers for which zero is fine, a C string, and a buffer of the length given.
    let n = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut parts);
        libc::strftime(out.as_mut_ptr().cast(), out.len(), form.as_ptr(), &parts)
    };
    String::from_utf8_lossy(&out[..n]).into_owned()
}

pub(crate) fn written(meta: &fs::Metadata) -> SystemTime {
    meta.modified().unwrap_or(UNIX_EPOCH)
}

impl Places {
    /// `private` is made if it is not there.
    pub fn open(private: &Path, game: &Path) -> Result<Self, String> {
        let failed = |path: &Path, e: io::Error| format!("{}: {e}", path.display());
        let game = game.canonicalize().map_err(|e| failed(game, e))?;
        if !private.is_absolute() || private.components().any(|c| c == Component::ParentDir) {
            return Err("The private folder needs a full path.".into());
        }
        // Checked before anything is made, and through every symbolic link.
        let resolved = resolve(private).map_err(|e| failed(private, e))?;
        if resolved.starts_with(&game) || game.starts_with(&resolved) {
            return Err("The private folder and the game’s folder are inside each other.".into());
        }
        // A link counts even when it leads nowhere: the player's saves stay there after the app itself has moved.
        if resolved
            .ancestors()
            .any(|f| f.join(HALO_COUCH).symlink_metadata().is_ok())
        {
            return Err(format!(
                "{} is inside Halo Couch’s folder.",
                resolved.display()
            ));
        }
        fs::create_dir_all(&resolved).map_err(|e| failed(&resolved, e))?;
        Ok(Self {
            private: resolved,
            game,
            unread: Arc::default(),
        })
    }
    pub fn private(&self) -> &Path {
        &self.private
    }
    pub fn game(&self) -> &Path {
        &self.game
    }

    /// Does this path stay in the private folder, links included?
    pub(crate) fn holds(&self, path: &Path) -> bool {
        path.canonicalize()
            .is_ok_and(|real| real.starts_with(&self.private))
    }

    /// Our own Forge maps, newest first: `Creations/GAME-MAP-NUMBER-NUMBER.mvar`.
    pub fn creations(&self) -> Creations {
        let mut found = Vec::new();
        for item in entries(&self.private.join("Creations")) {
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let Some(key) = creation_key(&name) else {
                continue;
            };
            // `DirEntry::metadata` does not follow a link, so a link is not a file here.
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_file() && (64..=4 << 20).contains(&meta.len()) {
                found.push((written(&meta), key, format!("Creations/{name}")));
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        let mut groups = Creations::new();
        for (when, key, file) in found {
            groups.entry(key).or_default().push(Layout {
                name: format!("Forge · {}", date(when)),
                file,
                extra: false,
            });
        }
        groups
    }

    /// Our own films of these games, newest first. An engine keeps its files in `GAME-NUMBER` folders here.
    pub fn films<'a>(&self, games: impl IntoIterator<Item = &'a str>) -> Vec<Film> {
        let games: Vec<&str> = games.into_iter().collect();
        let mut found = Vec::new();
        for folder in entries(&self.private) {
            let name = folder.file_name().to_string_lossy().into_owned();
            let Some((game, kind)) = name.rsplit_once('-') else {
                continue;
            };
            if games.contains(&game) && kind.parse::<u32>().is_ok() {
                films_in(&folder.path(), game, 3, &mut found);
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.file.cmp(&b.1.file)));
        found.into_iter().map(|(_, film)| film).collect()
    }

    /// Where a mission's checkpoint is kept. `name` is `GAME-MAP`, or [`Progress::file`].
    pub fn saved_game(&self, name: &str) -> PathBuf {
        self.private.join(SAVES).join(format!("{name}.save"))
    }
    /// Notes what is known about a checkpoint, beside it.
    pub fn note(&self, progress: &Progress) -> Result<(), String> {
        let folder = self.private.join(SAVES);
        fs::create_dir_all(&folder).map_err(|e| format!("{SAVES}: {e}"))?;
        replace(&folder.join(format!("{}.json", progress.name())), progress)
    }
    /// The missions to go on with, each once, the one played last first.
    pub fn progress(&self) -> Vec<Progress> {
        let saves = self.private.join(SAVES);
        let older = checkpoints(&saves.join(OLDER));
        let all: Vec<_> = checkpoints(&saves)
            .into_iter()
            .chain(older.iter().cloned())
            .collect();
        // Whoever began a mission anew and left at once wants the checkpoint that made room for it. If that one is as short,
        // the same is true of it, and so on to the first.
        let (mut short, mut found): (Vec<_>, Vec<_>) = all
            .iter()
            .cloned()
            .partition(|(_, progress)| progress.is_short());
        // But not one from before the mission was finished, or a run by mistake would keep it open for ever.
        let finished = |of: &Progress| {
            let note = saves.join(format!("{}.json", of.file()));
            let note = of.finished.then(|| fs::symlink_metadata(note).ok());
            note.flatten().map(|meta| written(&meta))
        };
        short.retain(|(when, short)| {
            !all.iter()
                .any(|(_, other)| other.name() == short.name() && finished(other) > Some(*when))
        });
        // In the place of one that somebody has gone on from is what became of it.
        for item in &mut short {
            for _ in 0..all.len() {
                let next = all.iter().find(|(_, other)| {
                    other.from.is_some()
                        && other.from == item.1.older
                        && other.name() == item.1.name()
                });
                let Some(next) = next else { break };
                item.clone_from(next);
            }
        }
        found.extend(short.into_iter().rev());
        let mut seen = HashSet::new();
        // A finished one does not hide what others have not finished.
        found.retain(|(_, progress)| !progress.finished && seen.insert(progress.name()));
        for (when, progress) in &mut found {
            let longer = older.iter().any(|(_, other)| {
                let same = other.name() == progress.name() && !other.finished;
                same && other.time() / 2 > progress.time()
            });
            progress.instead = longer.then(|| local_time(*when, c"%b %d, %H:%M"));
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.map.cmp(&b.1.map)));
        found.into_iter().map(|(_, progress)| progress).collect()
    }

    /// The controllers of earlier evenings. A file that is damaged or not there is an empty list: it only helps the page
    /// that shows them.
    pub fn remembered(&self) -> Vec<Remembered> {
        let bytes = fs::read(self.private.join(CONTROLLERS)).ok();
        bytes
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn remember_controllers(&self, kept: &[Remembered]) -> Result<(), String> {
        replace(&self.private.join(CONTROLLERS), &kept)
    }

    /// The names that players 1 to 4 have typed. Without the file, or when it is damaged, nobody has one.
    pub fn names(&self) -> Names {
        let bytes = fs::read(self.private.join(NAMES)).ok();
        let all: Option<Vec<Option<String>>> = bytes.and_then(|b| serde_json::from_slice(&b).ok());
        let mut all = all.unwrap_or_default().into_iter();
        std::array::from_fn(|_| clean(&all.next()??))
    }
    pub fn remember_names(&self, names: &Names) -> Result<(), String> {
        replace(&self.private.join(NAMES), names)
    }

    /// For a match that ends: who sat where, and how it ended.
    pub fn leave(&self, ended: &Ended) -> Result<(), String> {
        replace(&self.private.join(LEFT), ended)
    }
    /// What the last match left. Only once, so that nobody takes an older match's word for this one's.
    pub fn take_left(&self) -> Option<Ended> {
        let path = self.private.join(LEFT);
        let bytes = fs::read(&path).ok()?;
        // Our own note from one program to the other. Read means used.
        let _ = fs::remove_file(&path);
        serde_json::from_slice(&bytes).ok()
    }

    /// Gives the settings that cannot be read another name. If that fails they stay where they are, and
    /// [`Self::remember_changes`] writes nothing. Only for who has the [`Self::settings_turn`].
    fn settings_aside(&self) -> bool {
        let path = self.private.join(LOBBY);
        let aside = (0..100)
            .map(|n| match n {
                0 => format!("{LOBBY}.bad"),
                n => format!("{LOBBY}.bad{n}"),
            })
            .map(|name| self.private.join(name))
            .find(|p| p.symlink_metadata().is_err());
        let kept = aside.is_some_and(|to| fs::rename(&path, to).is_ok());
        self.unread.store(!kept, Relaxed);
        kept
    }
    /// The menu's settings and last choices. A damaged file is set aside under another name, never lost, and what can still
    /// be read of it counts.
    pub fn recall(&self) -> (Memory, Option<String>) {
        let path = self.private.join(LOBBY);
        let mut turn = None;
        loop {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return (Memory::default(), None);
                }
                // It stays where it is until something is to be saved: the next start may be able to read it.
                Err(e) => {
                    self.unread.store(true, Relaxed);
                    return (Memory::default(), Some(format!("{LOBBY}: {e}")));
                }
            };
            if let Ok(p) = serde_json::from_slice::<Preferences>(&bytes) {
                return (p.into(), None);
            }
            // Once more when it is our turn: somebody else may have mended it.
            let Some(turn) = &turn else {
                turn = Some(self.settings_turn());
                continue;
            };
            let mended = Preferences::mended(&bytes);
            // In its place, or the next one to look would find no settings at all.
            let new = mended.as_ref().map(|readable| staged(&path, readable));
            let ready = turn.is_ok() && new.as_ref().is_none_or(|new| new.is_ok());
            let kept = ready && self.settings_aside();
            self.unread.store(!kept, Relaxed);
            if let Some(Ok(new)) = new.filter(|_| kept) {
                let _ = new.place();
            }
            let words = match (kept, &mended) {
                (true, Some(_)) => {
                    "Some of the menu’s settings were damaged and reset. A copy was kept."
                }
                (true, None) => {
                    "The menu’s settings were damaged. A copy was kept. Using the defaults."
                }
                (false, _) => {
                    "The menu’s settings are damaged. What you change now will not be saved."
                }
            };
            let memory = mended.map_or_else(Memory::default, Memory::from);
            return (memory, Some(words.into()));
        }
    }

    /// Whoever writes the settings has to have this from reading them to replacing them. Free again when it is dropped.
    /// Nobody keeps it for longer than writing one small file takes.
    fn settings_turn(&self) -> Result<fs::File, String> {
        let failed = |e: io::Error| format!("{TURN}: {e}");
        let file = lock_file(&self.private.join(TURN)).map_err(failed)?;
        let began = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if began.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err("Another part of Halo was saving just then. Your next change will save this too.".into());
                }
                // A disk that knows no locks. There it is as it always was.
                Err(TryLockError::Error(_)) => return Ok(file),
            }
        }
    }

    /// Keeps the settings and the choices, all of them.
    pub fn remember(&self, plan: &MatchPlan, set_up: bool) -> Result<(), String> {
        self.remember_changes(plan, set_up, &mut Since::default())
    }
    /// Keeps what was changed here, and leaves everything else in the file as it is now. If that fails, the next call
    /// tries it again. Never in place of settings that nobody could read.
    pub fn remember_changes(
        &self,
        plan: &MatchPlan,
        set_up: bool,
        since: &mut Since,
    ) -> Result<(), String> {
        self.store_preferences(Preferences::of(plan, set_up), since)
    }
    pub(crate) fn store_preferences(
        &self,
        mine: Preferences,
        since: &mut Since,
    ) -> Result<(), String> {
        if since.0.as_ref() == Some(&mine) {
            return Ok(());
        }
        let path = self.private.join(LOBBY);
        let _turn = self.settings_turn()?;
        let mut there = None;
        let known = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.unread.store(false, Relaxed);
                true
            }
            _ if self.unread.load(Relaxed) => false,
            old => {
                there = old.ok().and_then(|b| serde_json::from_slice(&b).ok());
                there.is_some()
            }
        };
        let named = |e: &dyn std::fmt::Display| format!("{LOBBY}: {e}");
        let there: Option<Preferences> = there;
        let all = match there.zip(since.0.as_ref()) {
            Some((there, since)) => there.with_changes(since, &mine).map_err(|e| named(&e))?,
            None => mine.clone(),
        };
        // On the disk before the old file gives up its name. On a full disk the next start would find no settings at all.
        let new = staged(&path, &all)?;
        if !known && !self.settings_aside() {
            return Err(
                "The settings file that is there cannot be read, and stays as it is.".into(),
            );
        }
        new.place().map_err(|e| named(&e))?;
        since.0 = Some(mine);
        Ok(())
    }
}
/// The saved games in this folder that somebody can go on with, newest first, each with when it was made.
fn checkpoints(folder: &Path) -> Vec<(SystemTime, Progress)> {
    let mut found = Vec::new();
    for item in entries(folder) {
        let save = item.path();
        let there = item.metadata().ok().filter(|m| m.is_file() && m.len() > 0);
        let stem = save.file_stem().and_then(|s| s.to_str());
        let (Some(meta), Some(stem)) = (there, stem) else {
            continue;
        };
        if save.extension().is_none_or(|e| e != "save") {
            continue;
        }
        let Some(mut progress) = noted(&save) else {
            continue;
        };
        let name = progress.name();
        if of_mission(stem, &name) {
            progress.older = Some(stem.into());
        } else if stem != name {
            continue;
        }
        if ENGINES.contains(&progress.game.as_str()) && (1..=4).contains(&progress.players) {
            found.push((written(&meta), progress));
        }
    }
    found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    found
}

fn entries(folder: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}

/// `GAME-MAP`, if this is the name of a layout that was saved for one.
pub(crate) fn creation_key(name: &str) -> Option<String> {
    let parts: Vec<_> = name.strip_suffix(".mvar")?.split('-').collect();
    let &[game, map, token, ordinal] = parts.as_slice() else {
        return None;
    };
    let [m, t, o] = [map, token, ordinal].map(|n| n.parse::<u32>().ok());
    let (m, t, o) = (m?, t?, o?);
    let fine = matches!(game, "haloreach" | "halo3" | "groundhog" | "halo4")
        && m <= 230
        && t != 0
        && o != 0
        // Refuses `+1` and `007`.
        && name == format!("{game}-{m}-{t}-{o}.mvar");
    fine.then(|| format!("{game}-{m}"))
}
