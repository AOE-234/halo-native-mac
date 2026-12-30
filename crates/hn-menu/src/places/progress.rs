//! What is known about a mission that was left at a checkpoint: the note beside a saved game.
use super::*;

/// Seconds of play. Whoever left before that has only looked, or pressed the wrong button: Continue does not offer it while
/// there is another. Such a checkpoint is kept like any other.
const SHORT: u64 = 60;

/// A mission that was left at a checkpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// A new field needs a default, or the missions saved before an update are no longer offered: `tests/old_files.rs`.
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
    /// Seconds of play up to this checkpoint. Notes from before 28 December 2026 do not say, and what a note says about
    /// another saved game than the one beside it does not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played: Option<u64>,
    /// The saved game this is about: the two are written one after the other, and anything may happen in between.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<Made>,
    /// The one in `older` that this match went on from, as `GAME-MAP-DATE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// It was set aside, under this name.
    #[serde(skip)]
    pub older: Option<String>,
    /// When it was made, such as `Dec 24, 20:15`, if another one of this mission with much more play in it was set aside.
    /// Nobody should take the one for the other.
    #[serde(skip)]
    pub instead: Option<String>,
    /// The difficulty or the skulls could not be read, and are Normal or none now.
    #[serde(skip)]
    pub guessed: bool,
}
/// Tells one file from another one written to the same place later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    size: u64,
    /// Milliseconds since 1970: some copies keep no more than that.
    time: u64,
}
impl Made {
    pub(super) fn of(meta: &fs::Metadata) -> Self {
        let time = written(meta).duration_since(UNIX_EPOCH);
        Self {
            size: meta.len(),
            time: time.map_or(0, |t| t.as_millis() as u64),
        }
    }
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
            ..Self::default()
        })
    }
    /// What can be read of a note that is damaged somewhere: one wrong value must not hide the mission. `file`: its name,
    /// which begins with the game and the map. `None` if nobody can say how many players it was for.
    fn mended(bytes: &[u8], file: &str) -> Option<Self> {
        let found: serde_json::Map<_, _> = serde_json::from_slice(bytes).ok()?;
        let mut name = file.split(['-', '.']);
        let known = Self {
            game: name.next()?.into(),
            map: name.next()?.parse().ok()?,
            // As every campaign has it.
            mission: -1,
            difficulty: Options::default().difficulty as i32,
            ..Self::default()
        };
        let mut whole = serde_json::to_value(known).ok()?;
        let mut unread = vec!["difficulty", "skulls"];
        for (name, value) in found {
            let mut with = whole.clone();
            with[&name] = value;
            if Self::deserialize(&with).is_ok() {
                whole = with;
                unread.retain(|n| *n != name);
            }
        }
        // Without their number this is 0, and nobody goes on with that.
        let mut mended = Self::deserialize(whole).ok()?;
        mended.guessed = !unread.is_empty();
        Some(mended).filter(|p| p.players > 0)
    }
    /// `GAME-MAP`.
    pub fn name(&self) -> String {
        format!("{}-{}", self.game, self.map)
    }
    /// Its saved game, for [`Places::saved_game`].
    pub fn file(&self) -> String {
        match &self.older {
            Some(name) => format!("{OLDER}/{name}"),
            None => self.name(),
        }
    }
    /// Seconds of play. One that does not say counts as the longest.
    pub(super) fn time(&self) -> u64 {
        self.played.unwrap_or(u64::MAX)
    }
    /// Halo 2 begins the mission again for several players: it does not load their saved game, and stands still, black, if
    /// it is made to. The lobby says so, and their checkpoint is set aside, not written over.
    pub fn begins_again(&self) -> bool {
        self.game == "halo2" && self.players > 1
    }
    /// Hardly anything was played.
    pub(crate) fn is_short(&self) -> bool {
        self.played.is_some_and(|seconds| seconds < SHORT)
    }
}

/// Which saved game this is. `None`: there is none.
pub(crate) fn made(save: &Path) -> Option<Made> {
    fs::symlink_metadata(save).ok().map(|m| Made::of(&m))
}
/// The words of one note.
fn note_in(file: &Path) -> Option<Progress> {
    // `symlink_metadata` does not follow a link, so a link is not a file here.
    let meta = fs::symlink_metadata(file).ok()?;
    let small = meta.is_file() && meta.len() < 1 << 16;
    let bytes = small.then(|| fs::read(file).ok()).flatten()?;
    let note = serde_json::from_slice(&bytes).ok();
    note.or_else(|| Progress::mended(&bytes, file.file_name()?.to_str()?))
}
/// The match was stopped between putting its first checkpoint in its place and the note about it: that is still under the
/// name that [`Part`] gave it.
pub(crate) fn left_over_note(save: &Path) -> Option<PathBuf> {
    let (made, note) = (made(save)?, save.with_extension("json"));
    if note.symlink_metadata().is_ok() {
        return None;
    }
    let start = format!("{}.", note.file_name()?.to_str()?);
    entries(save.parent()?)
        .map(|item| item.path())
        .find(|file| {
            let name = file.file_name().and_then(|n| n.to_str());
            name.is_some_and(|n| n.starts_with(&start) && n.ends_with(".part"))
                && note_in(file).is_some_and(|note| note.save == Some(made))
        })
}
/// What is known about this saved game. A note about another one, which lay here before it, says neither how long this one
/// was played nor that it was finished.
pub(crate) fn noted(save: &Path) -> Option<Progress> {
    let mut note =
        note_in(&save.with_extension("json")).or_else(|| note_in(&left_over_note(save)?))?;
    if note.save.is_none() || note.save != made(save) {
        note.played = None;
        note.finished &= note.save.is_none();
    }
    Some(note)
}
/// Is `GAME-MAP-DATE` one of the mission `GAME-MAP`?
pub(crate) fn of_mission(stem: &str, name: &str) -> bool {
    stem.strip_prefix(name).is_some_and(|s| s.starts_with('-'))
}
