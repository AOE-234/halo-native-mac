//! What the menu keeps between two starts, and how to read it when a part of it is damaged.
use crate::{MatchPlan, Options, SavedChoice, Shelves};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The form of Halo Couch's `Lobby.json`, with more in it. A new field needs a default, or everybody's settings are gone
/// after an update: `tests/old_files.rs`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preferences {
    pub options: Options,
    pub selection: SavedChoice,
    /// The last choice in every other game.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub games: HashMap<String, SavedChoice>,
    #[serde(default, skip_serializing_if = "nothing")]
    pub shelves: Shelves,
    /// The page about macOS's questions was read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub set_up: bool,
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
impl From<Preferences> for Memory {
    fn from(p: Preferences) -> Self {
        Self {
            options: p.options,
            selection: Some(p.selection),
            games: p.games,
            shelves: p.shelves,
            set_up: p.set_up,
        }
    }
}

/// The settings as this program read or last saved them. What is no longer like that was changed here, and only that is
/// saved: somebody else may have changed something else meanwhile. Without them everything counts as changed.
#[derive(Clone, Debug, Default)]
pub struct Since(pub(crate) Option<Preferences>);
impl Since {
    /// Nothing was changed yet.
    pub fn now(plan: &MatchPlan, set_up: bool) -> Self {
        Self(Some(Preferences::of(plan, set_up)))
    }
    /// The lists have changed, and with them what is chosen. No player did that, so it is not saved as their choice.
    pub(crate) fn follows(&mut self, before: &SavedChoice, after: SavedChoice) {
        if let Some(since) = self.0.as_mut().filter(|s| s.selection == *before) {
            since.selection = after;
        }
    }
    /// The options that a match has saved, and that count here too now.
    pub(crate) fn takes(&mut self, options: &Options) {
        if let Some(since) = &mut self.0 {
            since.options.pads.clone_from(&options.pads);
            since.options.volume = options.volume;
        }
    }
}

impl Preferences {
    pub fn of(plan: &MatchPlan, set_up: bool) -> Self {
        Self {
            options: plan.options.clone(),
            selection: plan.saved(),
            games: plan.recent.clone(),
            shelves: plan.shelves.clone(),
            set_up,
        }
    }
    /// These, as they are in the file, with what was changed in `mine` after `since`: each setting for itself, and for
    /// each game the choice of mode, rules, map and layout as a whole.
    pub fn with_changes(&self, since: &Self, mine: &Self) -> serde_json::Result<Self> {
        let mut all = serde_json::to_value(self)?;
        change(&mut all, &json!(since), &json!(mine));
        let mut all = Self::deserialize(all)?;
        // Whoever only goes to another game keeps the choice of the one before as it was, and changes nothing about it.
        let (old, mut choices) = (since.choices(), self.choices());
        for (game, choice) in mine.choices() {
            if old.get(&game) != Some(&choice) {
                choices.insert(game, choice);
            }
        }
        let stays = mine.selection.game == since.selection.game;
        let game = if stays { self } else { mine }.selection.game.clone();
        all.selection = choices.remove(&game).unwrap_or(mine.selection.clone());
        all.games = choices;
        Ok(all)
    }
    /// The last choice in every game.
    fn choices(&self) -> HashMap<String, SavedChoice> {
        let mut all = self.games.clone();
        all.insert(self.selection.game.clone(), self.selection.clone());
        all
    }
    /// What can be read of a file that is damaged somewhere. `None`: nothing, it is not even a list of names and values.
    pub fn mended(bytes: &[u8]) -> Option<Self> {
        let found: Value = serde_json::from_slice(bytes).ok()?;
        let mut whole = serde_json::to_value(Self::default()).ok()?;
        found.as_object()?;
        keep(&mut whole, "", &found);
        Self::deserialize(whole).ok()
    }
}
/// Puts into `all` what is in `mine` and not in `since`. A list counts as one value.
fn change(all: &mut Value, since: &Value, mine: &Value) {
    let (Some(to), Some(new)) = (all.as_object_mut(), mine.as_object()) else {
        all.clone_from(mine);
        return;
    };
    // What is as always is not written at all.
    for name in since.as_object().into_iter().flat_map(|old| old.keys()) {
        if !new.contains_key(name) {
            to.remove(name);
        }
    }
    for (name, value) in new {
        if since.get(name) != Some(value) {
            change(to.entry(name).or_insert(Value::Null), &since[name], value);
        }
    }
}
/// Puts `found` at this place of `whole`, or as much of it as can be read: one wrong value must not cost all the others.
fn keep(whole: &mut Value, at: &str, found: &Value) {
    let fits = |whole: &Value| Preferences::deserialize(whole).is_ok();
    let Some(place) = whole.pointer_mut(at) else {
        return;
    };
    let before = std::mem::replace(place, found.clone());
    if fits(whole) {
        return;
    }
    if let Some(place) = whole.pointer_mut(at) {
        *place = before;
    }
    match found {
        Value::Object(fields) => {
            for (name, value) in fields {
                let Some(Value::Object(there)) = whole.pointer_mut(at) else {
                    return;
                };
                // What is empty or as always is not written, so its place may have to be made.
                let new = !there.contains_key(name);
                if new {
                    there.insert(name.clone(), json!({}));
                }
                let below = name.replace('~', "~0").replace('/', "~1");
                keep(whole, &format!("{at}/{below}"), value);
                if new
                    && !fits(whole)
                    && let Some(Value::Object(there)) = whole.pointer_mut(at)
                {
                    there.remove(name);
                }
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                keep(whole, &format!("{at}/{i}"), item);
            }
        }
        _ => {}
    }
}
