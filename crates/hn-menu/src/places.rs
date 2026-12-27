//! The one private folder that belongs to this app. Forge maps, films and the menu's settings are looked for there and
//! nowhere else. Halo Couch's folders are refused, because they hold the user's saves; the game's folder is only read.
//! `hn-mcc`'s `Folders` has the same rules for the game itself.
use crate::{
    Creations, ENGINES, Ended, LaunchRequest, Layout, MatchPlan, Options, SavedChoice, Shelves,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs, io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Whoever has one of these beside or above it is Halo Couch, or a copy of it.
const HALO_COUCH: &str = "Halo Couch.app";
const LOBBY: &str = "Lobby.json";
/// What a match leaves for the lobby.
const LEFT: &str = "Seats.json";
/// The checkpoints that matches keep, `GAME-MAP.save`, each with what is known about it beside it, `GAME-MAP.json`.
const SAVES: &str = "Saved games";

/// Both folders without symbolic links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    private: PathBuf,
    game: PathBuf,
}

/// A saved film of one game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Film {
    pub game: String,
    pub name: String,
    pub file: PathBuf,
}

/// A mission that was left at a checkpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub game: String,
    pub map: i32,
    pub insertion: i32,
    pub mission: i32,
    pub players: usize,
    pub difficulty: i32,
    pub skulls: u64,
    /// The mission was finished afterwards, so nobody wants to go on with it.
    #[serde(default)]
    pub finished: bool,
}
impl Progress {
    /// What to keep beside a checkpoint of this match. `None` when it has none to keep.
    pub fn of(request: &LaunchRequest) -> Option<Self> {
        Some(Self {
            game: request.game.clone(),
            map: request.map.filter(|_| request.mode == Some(1))?,
            insertion: request.insertion,
            mission: request.mission,
            players: request.players.len(),
            difficulty: request.difficulty,
            skulls: request.skulls,
            finished: false,
        })
    }
    /// `GAME-MAP`.
    pub fn name(&self) -> String {
        format!("{}-{}", self.game, self.map)
    }
}

/// The form of Halo Couch's `Lobby.json`, with more in it.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preferences {
    options: Options,
    selection: SavedChoice,
    /// The last choice in every other game.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    games: HashMap<String, SavedChoice>,
    #[serde(default, skip_serializing_if = "nothing")]
    shelves: Shelves,
    /// The page about macOS's questions was read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    set_up: bool,
}
fn nothing(shelves: &Shelves) -> bool {
    *shelves == Shelves::default()
}

/// What the menu knew when it was closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub options: Options,
    pub selection: Option<SavedChoice>,
    pub games: HashMap<String, SavedChoice>,
    pub shelves: Shelves,
    /// The page about macOS's questions was read.
    pub set_up: bool,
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
    let seconds = when
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as libc::time_t);
    let mut out = [0u8; 40];
    // SAFETY: plain numbers for which zero is fine, a C string, and a buffer of the length given.
    let n = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut parts);
        libc::strftime(
            out.as_mut_ptr().cast(),
            out.len(),
            c"%b %e, %H:%M:%S".as_ptr(),
            &parts,
        )
    };
    String::from_utf8_lossy(&out[..n]).replace("  ", " ")
}

fn written(meta: &fs::Metadata) -> SystemTime {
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
        // A link counts even when it leads nowhere: the user's saves stay there after the app itself has moved.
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

    /// Where a mission's checkpoint is kept. `name` is `GAME-MAP`.
    pub fn saved_game(&self, name: &str) -> PathBuf {
        self.private.join(SAVES).join(format!("{name}.save"))
    }
    /// Notes what is known about a checkpoint, beside it.
    pub fn note(&self, progress: &Progress) -> Result<(), String> {
        let folder = self.private.join(SAVES);
        fs::create_dir_all(&folder).map_err(|e| format!("{SAVES}: {e}"))?;
        replace(&folder.join(format!("{}.json", progress.name())), progress)
    }
    /// The missions to go on with, the one played last first.
    pub fn progress(&self) -> Vec<Progress> {
        let mut found = Vec::new();
        for item in entries(&self.private.join(SAVES)) {
            let path = item.path();
            // `DirEntry::metadata` does not follow a link, so a link is not a file here.
            let small = item
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() < 1 << 16);
            if !small || path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let read = fs::read(&path).ok();
            let Some(progress) =
                read.and_then(|bytes| serde_json::from_slice::<Progress>(&bytes).ok())
            else {
                continue;
            };
            let save = self.saved_game(&progress.name());
            let there = fs::symlink_metadata(&save).ok().filter(|m| m.is_file());
            let fits = ENGINES.contains(&progress.game.as_str())
                && path.file_stem().is_some_and(|s| *s == *progress.name())
                && (1..=4).contains(&progress.players);
            if let Some(meta) = there.filter(|m| m.len() > 0 && fits && !progress.finished) {
                found.push((written(&meta), progress));
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.map.cmp(&b.1.map)));
        found.into_iter().map(|(_, progress)| progress).collect()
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

    /// The menu's settings and last choices. A damaged file is set aside under another name, never lost.
    pub fn recall(&self) -> (Memory, Option<String>) {
        let path = self.private.join(LOBBY);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return (Memory::default(), None);
            }
            Err(e) => return (Memory::default(), Some(format!("{LOBBY}: {e}"))),
        };
        match serde_json::from_slice::<Preferences>(&bytes) {
            Ok(p) => {
                let memory = Memory {
                    options: p.options,
                    selection: Some(p.selection),
                    games: p.games,
                    shelves: p.shelves,
                    set_up: p.set_up,
                };
                (memory, None)
            }
            Err(_) => {
                let aside = (0..100)
                    .map(|n| match n {
                        0 => format!("{LOBBY}.bad"),
                        n => format!("{LOBBY}.bad{n}"),
                    })
                    .map(|name| self.private.join(name))
                    .find(|p| !p.exists());
                let kept = aside.is_some_and(|to| fs::rename(&path, to).is_ok());
                let words = if kept {
                    "The menu’s settings were damaged. A copy was kept. Using the defaults."
                } else {
                    "The menu’s settings are damaged. Using the defaults."
                };
                (Memory::default(), Some(words.into()))
            }
        }
    }

    /// Keeps the settings and the choices.
    pub fn remember(&self, plan: &MatchPlan, set_up: bool) -> Result<(), String> {
        let kept = Preferences {
            options: plan.options.clone(),
            selection: plan.saved(),
            games: plan.recent.clone(),
            shelves: plan.shelves.clone(),
            set_up,
        };
        replace(&self.private.join(LOBBY), &kept)
    }
}

/// The new file replaces the old one in one step.
fn replace(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let part = path.with_file_name(format!("{name}.part"));
    fs::write(&part, bytes)
        .and_then(|()| fs::rename(&part, path))
        .map_err(|e| format!("{name}: {e}"))
}

fn entries(folder: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}

fn films_in(folder: &Path, game: &str, depth: usize, found: &mut Vec<(SystemTime, Film)>) {
    for item in entries(folder) {
        let path = item.path();
        // Links are neither: a film may not lead out of the private folder.
        let Ok(meta) = item.metadata() else { continue };
        if meta.is_dir() && depth > 0 {
            films_in(&path, game, depth - 1, found);
        } else if meta.is_file()
            && meta.len() > 0
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("film"))
        {
            let when = written(&meta);
            let film = Film {
                game: game.into(),
                name: format!("Film · {}", date(when)),
                file: path,
            };
            found.push((when, film));
        }
    }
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
