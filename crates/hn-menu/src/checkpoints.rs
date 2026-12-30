//! The checkpoints that campaign matches leave on the disk, for "Continue" in the lobby. Every mission has one place,
//! `Saved games/GAME-MAP.save`, with a note about it beside it, `GAME-MAP.json`. Only a match that went on from the
//! checkpoint lying there may write over it. Any other sets it aside in `Saved games/older` first,
//! and nothing is ever deleted there.
use crate::{
    Places, Progress,
    places::{self, Part},
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

/// What one match does with its mission's place.
pub struct Checkpoints {
    places: Places,
    /// `GAME-MAP`.
    name: String,
    /// What is known about this match. `None`: nothing is written beside its checkpoints, and nobody can go on from them.
    note: Option<Progress>,
    /// Seconds played before this match, when it goes on from a checkpoint. `None`: its note does not say.
    before: Option<u64>,
    /// What lies in the mission's place is this match's own: it went on from it, or has written it.
    own: bool,
}

impl Checkpoints {
    /// `resumed`: the saved game this match goes on from. One that begins again all the same keeps its hands off it.
    pub fn new(
        places: Places,
        name: String,
        note: Option<Progress>,
        resumed: Option<&Path>,
    ) -> Self {
        let resumed = resumed.filter(|_| !note.as_ref().is_some_and(Progress::begins_again));
        let real = |file: &Path| file.canonicalize().ok();
        let file = places.saved_game(&name);
        let own = resumed.is_some_and(|from| real(from).is_some() && real(from) == real(&file));
        let there = resumed.and_then(places::noted);
        let from = match resumed {
            // It takes that one's place, so it comes from where that one came from.
            Some(_) if own => there.as_ref().and_then(|n| n.from.clone()),
            Some(file) => file.file_stem().and_then(|s| s.to_str()).map(Into::into),
            None => None,
        };
        Self {
            before: match resumed {
                Some(_) => there.and_then(|n| n.played),
                None => Some(0),
            },
            own,
            places,
            name,
            note: note.map(|note| Progress { from, ..note }),
        }
    }

    /// Keeps a checkpoint of this match, `played` after it began. Gives its place. After a mistake the older one is still
    /// there, and the next checkpoint can try again.
    pub fn keep(&mut self, game: &[u8], played: Duration) -> Result<PathBuf, String> {
        let file = self.places.saved_game(&self.name);
        let failed = |e: io::Error| format!("{}: {e}", file.display());
        if let Some(folder) = file.parent() {
            places::real_folder(folder).map_err(failed)?;
            fs::create_dir_all(folder).map_err(failed)?;
        }
        // Both are on the disk before anything else changes: a full disk changes nothing.
        let save = Part::write(&file, game).map_err(failed)?;
        let mut beside = None;
        if let Some(note) = &mut self.note {
            note.played = self.before.map(|before| before + played.as_secs());
            note.save = Some(save.made);
            let bytes = serde_json::to_vec_pretty(note).map_err(|e| e.to_string())?;
            beside = Some(Part::write(&file.with_extension("json"), &bytes).map_err(failed)?);
        }
        if !self.own {
            self.set_aside(&file).map_err(failed)?;
            self.own = true;
        }
        // Whoever is stopped between these two leaves a note about the save before, which counts as none: `noted`.
        save.place().map_err(failed)?;
        beside.map_or(Ok(()), Part::place).map_err(failed)?;
        Ok(file)
    }

    /// The mission is over, so nobody wants to go on with it: not from this match's checkpoint, not from the one it went on
    /// from, and so on back to the first. Says nothing about another match's, and ends at one whose note is not there or is
    /// about another saved game.
    pub fn finish(&mut self) -> Result<(), String> {
        let Some(ours) = &self.note else {
            return Ok(());
        };
        let older = |from: &Option<String>| {
            let name = from
                .as_ref()
                .filter(|s| places::of_mission(s, &self.name))?;
            let plain = !name.contains('/');
            plain.then(|| self.places.saved_game(&format!("{}/{name}", places::OLDER)))
        };
        let slot = self.places.saved_game(&self.name);
        let mut next = if self.own {
            Some(slot.clone())
        } else {
            older(&ours.from)
        };
        let mut seen = HashSet::new();
        while let Some(save) = next.filter(|save| seen.insert(save.clone())) {
            for folder in [slot.parent(), save.parent()].into_iter().flatten() {
                places::real_folder(folder).map_err(|e| e.to_string())?;
            }
            let Some(made) = places::made(&save) else {
                break;
            };
            let fits = |note: &Progress| note.save.is_none_or(|of| of == made);
            let note = match places::noted(&save).filter(fits) {
                Some(note) => note,
                None if save == slot => ours.clone(),
                None => break,
            };
            if note.finished {
                break;
            }
            next = older(&note.from);
            let over = Progress {
                finished: true,
                save: Some(made),
                ..note
            };
            places::replace(&save.with_extension("json"), &over)?;
        }
        Ok(())
    }

    /// Makes room for this match's first checkpoint. What lies there gets a second name in `older` and loses its note:
    /// at every moment one of the two places has both, and a saved game never stands beside another one's note.
    fn set_aside(&self, save: &Path) -> io::Result<()> {
        let note = save.with_extension("json");
        if let Some(left) = places::left_over_note(save) {
            fs::rename(left, &note)?;
        }
        match fs::symlink_metadata(save) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(there) => {
                let older = save.with_file_name(places::OLDER);
                places::real_folder(&older)?;
                fs::create_dir_all(&older)?;
                let date = places::stamp(places::written(&there));
                let free = |file: &Path| file.symlink_metadata().is_err();
                let to = (1..100)
                    .map(|n| match n {
                        1 => format!("{}-{date}.save", self.name),
                        n => format!("{}-{date}-{n}.save", self.name),
                    })
                    .map(|name| older.join(name))
                    // A note alone is there if the program was stopped between the two links below.
                    .find(|to| free(to) && free(&to.with_extension("json")))
                    .ok_or(io::ErrorKind::AlreadyExists)?;
                let to_note = to.with_extension("json");
                match fs::hard_link(&note, &to_note) {
                    // An older one has none.
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
                fs::hard_link(save, &to).inspect_err(|_| {
                    let _ = fs::remove_file(&to_note);
                })?;
            }
        }
        match fs::remove_file(note) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
