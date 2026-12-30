//! What the players have chosen, and what they can choose next. Ported from Halo Couch's `catalog` crate.
use crate::{
    CollectionData, Creations, Fits, LaunchProblem, Layout, Level, MatchField, Memory, Mode,
    Options, Progress, Rule, SKULLS, SavedChoice, Skull, Title, skulls_of,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

const FORGE_CANVASES: [i32; 8] = [161, 162, 163, 209, 124, 125, 126, 127];
/// Foundry and Sandbox. Halo 3 has no empty layout for them, so the rule for the others is not for these.
const HALO3_CANVASES: [i32; 2] = [90, 99];
// "2 on 1" actually benches seat four even though the title still polls it.
const TWO_ON_ONE: &str = "game_variants/24_2_on_1.bin";
const THREE_ON_ONE: &str = "game_variants/25_3_on_1.bin";
const ASOMATOUS: &str = "hopper_map_variants/grif_asomatous_rigour.mvar";
const HANGAR: &str = "hopper_map_variants/grif_hangar.mvar";
/// Two sides of Firefight. The engine refuses it for one player.
const REACH_VERSUS: &str = "game_variants/hr_ff_versus_2turns.bin";
const THREE_SEATS: [&str; 3] = ["P1 & P3 vs P2", "P1 & P2 vs P3", "P1 vs P2 & P3"];
const FOUR_SEATS: [&str; 3] = [
    "P1 & P3 vs P2 & P4",
    "P1 & P2 vs P3 & P4",
    "P1 vs P2, P3, P4",
];
/// Lately played maps that are kept for each game: three rows of the map page.
const RECENT: usize = 12;

/// What the players come back to, for each game by its id. Maps are named by [`MatchPlan::key`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shelves {
    /// Played lately, the newest first.
    pub recent: BTreeMap<String, Vec<String>>,
    pub favourites: BTreeMap<String, Vec<String>>,
}

/// A clone shares the read-only game library. Its menu and selections are independent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchPlan {
    pub data: Arc<CollectionData>,
    pub game_id: usize,
    pub mode_id: usize,
    pub rule_id: usize,
    pub map_id: usize,
    pub layout_id: usize,
    pub rules: Vec<Rule>,
    pub maps: Vec<Level>,
    pub layouts: Vec<Layout>,
    pub recent: HashMap<String, SavedChoice>,
    pub shelves: Shelves,
    pub creations: Creations,
    pub options: Options,
    pub team_pick: usize,
    /// How many play, as far as the lobby knows. Some choices only make sense for more than two.
    party: usize,
}

impl MatchPlan {
    pub fn new(
        data: impl Into<Arc<CollectionData>>,
        mut options: Options,
        saved: Option<SavedChoice>,
        creations: Creations,
    ) -> Self {
        let data = data.into();
        options.normalize();
        let desired = saved.as_ref().map_or("halo3", |s| s.game.as_str());
        let game_id = data.games.iter().position(|g| g.id == desired).unwrap_or(0);
        let mode_id = saved
            .as_ref()
            .and_then(|s| {
                data.games[game_id]
                    .modes
                    .iter()
                    .position(|m| m.id == s.mode)
            })
            .unwrap_or(0);
        let mut this = Self {
            data,
            game_id,
            mode_id,
            rule_id: 0,
            map_id: 0,
            layout_id: 0,
            rules: vec![],
            maps: vec![],
            layouts: vec![],
            recent: HashMap::new(),
            shelves: Shelves::default(),
            creations,
            options,
            team_pick: 0,
            party: 0,
        };
        this.refresh_rules(saved.as_ref());
        this
    }
    /// With everything the menu knew when it was closed.
    pub fn from_memory(
        data: impl Into<Arc<CollectionData>>,
        memory: Memory,
        creations: Creations,
    ) -> Self {
        let mut this = Self::new(data, memory.options, memory.selection, creations);
        (this.recent, this.shelves) = (memory.games, memory.shelves);
        this
    }
    pub fn game(&self) -> &Title {
        &self.data.games[self.game_id]
    }
    pub fn mode(&self) -> &Mode {
        &self.game().modes[self.mode_id]
    }
    pub fn rule(&self) -> &Rule {
        &self.rules[self.rule_id]
    }
    pub fn level(&self) -> &Level {
        &self.maps[self.map_id]
    }
    pub fn layout(&self) -> &Layout {
        &self.layouts[self.layout_id]
    }
    pub fn key(&self) -> String {
        if self.mode().is_ops() {
            format!("mission-{}", self.rule().mission)
        } else {
            format!("map-{}", self.level().key)
        }
    }
    pub fn match_name(&self) -> &str {
        if !self.mode().is_ops() && (self.mode().mode == 1 || self.mode().id == "forge") {
            &self.mode().name
        } else {
            &self.rule().name
        }
    }
    pub fn detail(&self) -> &str {
        let detail = self.rule().detail.trim();
        if detail.is_empty() {
            &self.mode().name
        } else {
            detail
        }
    }
    pub fn kind(&self) -> &'static str {
        if self.mode().id == "forge" {
            "Shared editor"
        } else if self.rule().team {
            "Team game"
        } else if self.mode().is_coop() {
            "Co-op"
        } else {
            "Free for all"
        }
    }
    pub fn saved(&self) -> SavedChoice {
        SavedChoice {
            game: self.game().id.clone(),
            mode: self.mode().id.clone(),
            rule: self.rule().file.clone(),
            map: self.level().key.clone(),
            layout: self.layout().file.clone(),
        }
    }
    fn cycle(index: usize, shift: isize, count: usize) -> usize {
        (index + shift.rem_euclid(count as isize) as usize) % count
    }

    fn classic_juggernaut(&self) -> bool {
        self.game().id == "halo2" && self.mode().id == "juggernaut"
    }
    /// Match the lists to the current party, including a late fourth
    /// join or a restored choice. Keep compatible rules, maps and personal layouts.
    /// True when what is offered may have changed.
    pub fn set_party_size(&mut self, seats: usize) -> bool {
        if self.party == seats {
            return false;
        }
        let was = std::mem::replace(&mut self.party, seats);
        // Teams come and go with the third player.
        if !self.classic_juggernaut() || (was == 4) == (seats == 4) {
            return true;
        }
        let before = self.saved();
        self.refresh_rules(Some(&before));
        true
    }
    fn refresh_rules(&mut self, saved: Option<&SavedChoice>) {
        let list = &self.mode().rules;
        let all = self.options.more || list.iter().all(|r| r.extra);
        let full = self.party == 4 && self.classic_juggernaut();
        self.rules = list
            .iter()
            .filter(|r| (all || !r.extra) && (!full || r.file != TWO_ON_ONE))
            .cloned()
            .collect();
        if full && let Some(at) = self.rules.iter().position(|r| r.file == THREE_ON_ONE) {
            self.rules[..=at].rotate_right(1);
        }
        // A rule that the game plays nowhere is no choice.
        let playable: Vec<_> = (self.rules.iter())
            .filter(|r| self.maps_of(r).any(|m| self.offered(r, m).is_some()))
            .cloned()
            .collect();
        if !playable.is_empty() {
            self.rules = playable;
        }
        // The verified catalog has five variants. Keep an invalid truncated
        // catalog navigable so arguments() can report the missing fourth seat.
        if self.rules.is_empty() {
            self.rules = self.mode().rules.clone();
        }
        self.rule_id = saved
            .and_then(|s| self.rules.iter().position(|r| r.file == s.rule))
            .unwrap_or(0);
        self.refresh_maps(saved, true)
    }
    /// The maps that the list has for this rule.
    fn maps_of(&self, rule: &Rule) -> impl Iterator<Item = &Level> {
        let available = &self.mode().maps;
        if rule.maps.is_empty() {
            return available.iter().collect::<Vec<_>>().into_iter();
        }
        let mut by_key = HashMap::with_capacity(available.len());
        for m in available {
            by_key.entry(&m.key).or_insert(m);
        }
        let there = rule.maps.iter().filter_map(|k| by_key.get(k).copied());
        there.collect::<Vec<_>>().into_iter()
    }
    fn refresh_maps(&mut self, saved: Option<&SavedChoice>, restore_layout: bool) {
        let rule = self.rule();
        let played = |m: &&Level| self.offered(rule, m).is_some();
        let mut maps: Vec<_> = self.maps_of(rule).filter(played).cloned().collect();
        if maps.is_empty() {
            maps = self.maps_of(rule).cloned().collect();
        }
        self.maps = maps;
        self.map_id = saved
            .and_then(|s| self.maps.iter().position(|m| m.key == s.map))
            .or_else(|| {
                // A blank Skyward canvas starts extra players over the edge.
                // Forerunner gives Halo 4 co-op a quick start without the long
                // movie and shared camera. Preserve each title's mission order.
                let start = match (self.game().id.as_str(), self.mode().id.as_str()) {
                    ("groundhog", "forge") => 155,
                    ("halo4", "campaign") => 106,
                    _ => return None,
                };
                self.maps.iter().position(|m| m.id == start)
            })
            .or_else(|| {
                let file = &self.rule().layout;
                self.maps
                    .iter()
                    .position(|m| !file.is_empty() && m.layouts.iter().any(|l| l.file == *file))
            })
            .unwrap_or(0);
        self.refresh_layouts(if restore_layout { saved } else { None });
    }
    fn refresh_layouts(&mut self, saved: Option<&SavedChoice>) {
        let (layouts, first) = self
            .offered(self.rule(), self.level())
            .unwrap_or_else(|| (vec![Layout::original()], 0));
        self.layout_id = saved
            .and_then(|s| layouts.iter().position(|l| l.file == s.layout))
            .unwrap_or(first);
        self.layouts = layouts;
    }
    /// The layouts of a map for this rule, and which of them a new choice begins with. `None` if the game plays the rule
    /// with none of them.
    fn offered(&self, rule: &Rule, level: &Level) -> Option<(Vec<Layout>, usize)> {
        let filter = rule
            .layouts
            .as_ref()
            .map(|files| files.iter().map(String::as_str).collect::<HashSet<_>>());
        let canvas = FORGE_CANVASES.contains(&level.id);
        let forge = self.mode().id == "forge";
        // Asomatous can spawn everyone outside the court. Dash starts on
        // the glass, but even walking can put players underneath it.
        let impact = self.game().id == "halo4" && level.id == 125;
        let impact_grifball = impact && self.mode().id == "grifball";
        let allowed: Vec<_> = level
            .layouts
            .iter()
            .filter(|l| !impact || l.file != ASOMATOUS)
            .filter(|l| {
                filter
                    .as_ref()
                    .is_none_or(|fs| fs.contains(l.file.as_str()))
            })
            .collect();
        let mut list: Vec<_> = allowed
            .iter()
            .copied()
            .filter(|l| self.options.more || !l.extra || l.file == rule.layout)
            .collect();
        let preferred = allowed
            .iter()
            .find(|l| !l.file.is_empty() && l.file == rule.layout)
            .map(|l| l.file.as_str());
        let original = rule
            .original_maps
            .as_ref()
            .map(|keys| keys.contains(&level.key))
            .or_else(|| filter.as_ref().map(|keys| keys.contains("") && !canvas))
            .unwrap_or(rule.layout.is_empty() || forge);
        if list.is_empty() && (canvas || !original) {
            list = allowed.clone();
        }
        let include_original = original || list.is_empty();
        // Resolve the stock preference *before* inserting personal files.
        // This keeps saved copies from taking over new games and curated courts.
        let default_file = preferred
            .or_else(|| {
                (impact_grifball && list.iter().any(|l| l.file == HANGAR)).then_some(HANGAR)
            })
            .or_else(|| {
                if (canvas && !forge) || !include_original {
                    list.first().map(|l| l.file.as_str())
                } else {
                    None
                }
            })
            .unwrap_or("");
        let mut layouts = Vec::with_capacity(list.len() + 1);
        if include_original {
            layouts.push(Layout::original());
        }
        if self.mode().mode == 3
            && let Some(personal) = self
                .creations
                .get(&format!("{}-{}", self.game().id, level.id))
        {
            layouts.extend_from_slice(personal);
        }
        layouts.extend(list.into_iter().cloned());
        if let Some(fits) = &self.data.fits {
            let plays = |l: &Layout| fits.plays(&self.game().id, rule, level, &l.file);
            layouts.retain(plays);
            if layouts.is_empty() {
                // Better one of the others than none.
                layouts.extend(allowed.into_iter().filter(|l| plays(l)).cloned());
            }
        }
        let first = (layouts.iter().position(|l| l.file == default_file))
            .or_else(|| layouts.iter().position(|l| !l.personal()))
            .unwrap_or(0);
        (!layouts.is_empty()).then_some((layouts, first))
    }

    /// What the games refuse is known now. All that they play stays chosen.
    pub(crate) fn know(&mut self, fits: Arc<Fits>) {
        let before = self.saved();
        Arc::make_mut(&mut self.data).fits = Some(fits);
        self.refresh_rules(Some(&before));
    }
    pub fn reload_creations(&mut self, list: Creations, file: Option<&str>) {
        let mut current = self.saved();
        if let Some(file) = file {
            current.layout = file.to_owned();
        }
        self.creations = list;
        // A map may be there only because of a layout of our own.
        self.refresh_maps(Some(&current), true);
    }
    pub fn change_title(&mut self, index: usize) {
        if index >= self.data.games.len() || index == self.game_id {
            return;
        }
        self.recent.insert(self.game().id.clone(), self.saved());
        self.game_id = index;
        let last = self.recent.get(&self.game().id).cloned();
        self.mode_id = last
            .as_ref()
            .and_then(|s| self.game().modes.iter().position(|m| m.id == s.mode))
            .unwrap_or(0);
        self.refresh_rules(last.as_ref());
    }
    pub fn change_mode(&mut self, index: usize) {
        let Some(next) = self.game().modes.get(index) else {
            return;
        };
        let old = (self.layout().personal() && matches!(next.id.as_str(), "slayer" | "forge"))
            .then(|| self.saved());
        self.mode_id = index;
        self.refresh_rules(old.as_ref());
    }
    pub fn change_rule(&mut self, index: usize) {
        if index >= self.rules.len() {
            return;
        }
        let before = self.saved();
        self.rule_id = index;
        if !self.rule().layout.is_empty() || self.mode().is_ops() {
            self.refresh_maps(None, true)
        } else {
            let keep = !before.layout.is_empty()
                && (self.mode().id == "slayer" || !before.layout.starts_with("Creations/"));
            self.refresh_maps(Some(&before), keep);
        }
    }
    pub fn change_map(&mut self, index: usize) {
        if index < self.maps.len() {
            self.map_id = index;
            self.refresh_layouts(None);
        }
    }
    pub fn change_layout(&mut self, index: usize) {
        if index < self.layouts.len() {
            self.layout_id = index;
        }
    }
    pub fn expanded(&mut self, expanded: bool) {
        let before = self.saved();
        self.options.more = expanded;
        self.refresh_rules(Some(&before));
    }
    /// Keep Show all reachable when only one main item remains.
    pub(crate) fn has_extras(&self, field: MatchField) -> bool {
        match field {
            MatchField::Rule => !self.mode().is_ops() && self.mode().rules.iter().any(|v| v.extra),
            MatchField::Layout => self.level().layouts.iter().any(|v| v.extra),
            _ => false,
        }
    }
    pub fn fields(&self) -> Vec<MatchField> {
        use MatchField::*;
        let mut rows = vec![];
        if self.game().modes.len() > 1 {
            rows.push(Mode)
        }
        if self.mode().mode != 1 && (self.rules.len() > 1 || self.has_extras(Rule)) {
            rows.push(Rule)
        }
        if self.maps.len() > 1 {
            rows.push(Map)
        }
        if self.layouts.len() > 1 || self.has_extras(Layout) {
            rows.push(Layout)
        }
        if self.mode().is_coop() {
            rows.push(Difficulty)
        }
        if self.offered_skulls() != 0 {
            rows.push(Skulls)
        }
        // Two players are always one against one.
        if self.rule().team && self.party > 2 {
            rows.push(Teams)
        }
        rows
    }
    /// The choice that has a picture for each entry: the map, the mission, or a chapter of Spartan Ops.
    pub fn map_field(&self) -> MatchField {
        if self.mode().is_ops() {
            MatchField::Rule
        } else {
            MatchField::Map
        }
    }
    /// The name of one entry's picture, and what it is remembered by.
    pub fn key_of(&self, index: usize) -> Option<String> {
        if self.mode().is_ops() {
            let rule = self.rules.get(index)?;
            Some(format!("mission-{}", rule.mission))
        } else {
            let level = self.maps.get(index)?;
            Some(format!("map-{}", level.key))
        }
    }
    /// How many entries [`Self::map_field`] has.
    pub fn map_count(&self) -> usize {
        self.count(self.map_field())
    }
    fn found(&self, keys: Option<&Vec<String>>) -> Vec<usize> {
        let all: Vec<_> = (0..self.map_count()).map(|i| self.key_of(i)).collect();
        let of = |key: &String| all.iter().position(|k| k.as_ref() == Some(key));
        keys.into_iter().flatten().filter_map(of).collect()
    }
    /// The entries played lately, the newest first. Only those that can be played in this mode.
    pub fn recent_maps(&self) -> Vec<usize> {
        self.found(self.shelves.recent.get(&self.game().id))
    }
    pub fn favourite_maps(&self) -> Vec<usize> {
        self.found(self.shelves.favourites.get(&self.game().id))
    }
    /// Maps that were built in Forge, or that are there to build on.
    pub fn forge_maps(&self) -> Vec<usize> {
        if self.mode().mode != 3 {
            return vec![];
        }
        (0..self.maps.len())
            .filter(|&i| {
                let id = &self.maps[i].id;
                FORGE_CANVASES.contains(id)
                    || HALO3_CANVASES.contains(id)
                    || self.forge_copies(i) > 0
            })
            .collect()
    }
    /// How many of the players' own Forge maps there are on this map that the chosen rule can be played on.
    pub fn forge_copies(&self, map: usize) -> usize {
        let of = |level: &Level| {
            let game = &self.game().id;
            let all = self.creations.get(&format!("{game}-{}", level.id));
            let fits = self.data.fits.as_ref();
            let plays =
                |l: &&Layout| fits.is_none_or(|f| f.plays(game, self.rule(), level, &l.file));
            all.map_or(0, |all| all.iter().filter(plays).count())
        };
        self.maps.get(map).map_or(0, of)
    }
    /// The newest of the players' own layouts for the chosen map, if there is one.
    pub fn choose_own_layout(&mut self) {
        if let Some(at) = self.layouts.iter().position(Layout::personal) {
            self.layout_id = at;
        }
    }
    pub fn is_favourite(&self, index: usize) -> bool {
        let list = self.shelves.favourites.get(&self.game().id);
        self.key_of(index)
            .is_some_and(|key| list.is_some_and(|l| l.contains(&key)))
    }
    pub fn turn_favourite(&mut self, index: usize) {
        let Some(key) = self.key_of(index) else {
            return;
        };
        let game = self.game().id.clone();
        let list = self.shelves.favourites.entry(game).or_default();
        match list.iter().position(|k| *k == key) {
            Some(at) => {
                list.remove(at);
            }
            None => list.push(key),
        }
    }
    /// This choice is being played now.
    pub fn note_played(&mut self) {
        let key = self.key();
        let list = self.shelves.recent.entry(self.game().id.clone());
        let list = list.or_default();
        list.retain(|k| *k != key);
        list.insert(0, key);
        list.truncate(RECENT);
    }
    /// After a finished mission: the one that follows it. False after the last one, and in a versus mode.
    pub fn next_mission(&mut self) -> bool {
        let field = self.map_field();
        let next = self.selected(field) + 1;
        let there = matches!(self.mode().mode, 1 | 2) && next < self.count(field);
        if there {
            self.set(field, next);
        }
        there
    }
    /// Chooses the mission of a saved game. False when this collection does not have it.
    pub fn choose_saved(&mut self, saved: &Progress) -> bool {
        let Some(game) = self.data.games.iter().position(|g| g.id == saved.game) else {
            return false;
        };
        let modes = &self.data.games[game].modes;
        let has = |m: &Mode| m.mode == 1 && m.maps.iter().any(|l| l.id == saved.map);
        let Some(mode) = modes.iter().position(has) else {
            return false;
        };
        self.change_title(game);
        if self.mode_id != mode {
            self.change_mode(mode);
        }
        let map = self.maps.iter().position(|l| l.id == saved.map);
        if let Some(map) = map {
            self.change_map(map);
        }
        map.is_some()
    }
    pub fn field_name(&self, field: MatchField) -> &'static str {
        match field {
            MatchField::Rule if self.mode().is_ops() => "Chapter",
            MatchField::Map if self.mode().mode == 1 => "Mission",
            _ => field.raw_value(),
        }
    }
    pub fn choices(&self, field: MatchField) -> Vec<String> {
        use MatchField::*;
        match field {
            Mode => self.game().modes.iter().map(|m| m.name.clone()).collect(),
            Rule => self.rules.iter().map(|r| r.name.clone()).collect(),
            Map => self.maps.iter().map(|m| m.name.clone()).collect(),
            Layout => self.layouts.iter().map(|l| l.name.clone()).collect(),
            Difficulty => Options::DIFFICULTIES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            Skulls => self.skull_bits().map(|b| SKULLS[b].name.into()).collect(),
            Teams => self.team_names().iter().map(|s| s.to_string()).collect(),
        }
    }
    pub(crate) fn count(&self, field: MatchField) -> usize {
        match field {
            MatchField::Mode => self.game().modes.len(),
            MatchField::Rule => self.rules.len(),
            MatchField::Map => self.maps.len(),
            MatchField::Layout => self.layouts.len(),
            MatchField::Difficulty => Options::DIFFICULTIES.len(),
            MatchField::Skulls => self.offered_skulls().count_ones() as usize,
            MatchField::Teams => self.team_names().len(),
        }
    }
    pub fn selected(&self, field: MatchField) -> usize {
        match field {
            MatchField::Mode => self.mode_id,
            MatchField::Rule => self.rule_id,
            MatchField::Map => self.map_id,
            MatchField::Layout => self.layout_id,
            MatchField::Difficulty => self.options.difficulty,
            MatchField::Skulls => 0,
            MatchField::Teams => self.team_pick,
        }
    }
    pub fn value(&self, field: MatchField) -> String {
        match field {
            MatchField::Mode => self.mode().name.clone(),
            MatchField::Rule => self.rule().name.clone(),
            MatchField::Map => self.level().name.clone(),
            MatchField::Layout => self.layout().name.clone(),
            MatchField::Difficulty => Options::DIFFICULTIES[self.options.difficulty].into(),
            MatchField::Skulls => match self.skulls().count_ones() {
                0 => "Off".into(),
                n => format!("{n} on"),
            },
            MatchField::Teams => self.team_names()[self.team_pick].into(),
        }
    }
    /// The skulls that can be chosen now, as bits.
    pub fn offered_skulls(&self) -> u64 {
        if self.mode().mode == 1 {
            skulls_of(&self.game().id)
        } else {
            0
        }
    }
    /// The skulls that are on for this match, as bits.
    pub fn skulls(&self) -> u64 {
        self.options.skulls & self.offered_skulls()
    }
    fn skull_bits(&self) -> impl Iterator<Item = usize> + use<> {
        let offered = self.offered_skulls();
        (0..SKULLS.len()).filter(move |b| offered >> b & 1 != 0)
    }
    /// The skull on this line of the list.
    pub fn skull(&self, index: usize) -> Option<&'static Skull> {
        self.skull_bits().nth(index).map(|b| &SKULLS[b])
    }
    /// Is this line of the skull list on?
    pub fn skull_is_on(&self, index: usize) -> bool {
        let bit = self.skull_bits().nth(index);
        bit.is_some_and(|b| self.options.skulls >> b & 1 != 0)
    }
    pub fn set(&mut self, field: MatchField, index: usize) {
        if index >= self.count(field) {
            return;
        }
        match field {
            MatchField::Mode => self.change_mode(index),
            MatchField::Rule => self.change_rule(index),
            MatchField::Map => self.change_map(index),
            MatchField::Layout => self.change_layout(index),
            MatchField::Difficulty => self.options.difficulty = index,
            // Any number can be on, so choosing one turns it over.
            MatchField::Skulls => {
                if let Some(bit) = self.skull_bits().nth(index) {
                    self.options.skulls ^= 1 << bit
                }
            }
            MatchField::Teams => self.team_pick = index,
        }
    }
    pub fn step(&mut self, field: MatchField, shift: isize) {
        if field == MatchField::Skulls || self.count(field) == 0 {
            return;
        }
        self.set(
            field,
            Self::cycle(self.selected(field), shift, self.count(field)),
        );
    }
    pub fn step_game(&mut self, shift: isize) {
        self.change_title(Self::cycle(self.game_id, shift, self.data.games.len()));
    }
    pub fn shuffle(&mut self) {
        let field = if self.mode().is_ops() && self.rules.len() > 1 {
            MatchField::Rule
        } else if self.maps.len() > 1 {
            MatchField::Map
        } else if self.layouts.len() > 1 {
            MatchField::Layout
        } else if self.rules.len() > 1 {
            MatchField::Rule
        } else {
            return;
        };
        // Every `RandomState` starts from other numbers.
        let random = RandomState::new().hash_one(self.map_id) as usize;
        let others = self.count(field) - 1;
        self.step(field, (1 + random % others) as isize);
    }
    pub fn supports_ai(&self) -> bool {
        matches!(
            (
                self.game().id.as_str(),
                self.mode().id.as_str(),
                self.mode().mode
            ),
            (
                "halo1" | "halo2" | "halo3" | "halo3odst" | "halo4" | "haloreach",
                "campaign",
                1
            ) | ("halo4", "spartan-ops", 2)
                | ("halo3odst" | "haloreach", "firefight", 5)
        ) && self.rule().file != REACH_VERSUS
    }
    fn team_names(&self) -> &'static [&'static str; 3] {
        if self.party == 4 {
            &FOUR_SEATS
        } else {
            &THREE_SEATS
        }
    }
    pub fn team_order(&self, seats: usize) -> &'static str {
        if seats == 1 {
            return "0";
        }
        let arrangements = match seats {
            4 => ["0101", "0011", "0111"],
            3 => ["010", "001", "011"],
            _ => ["01", "01", "01"],
        };
        arrangements[self.team_pick]
    }
    /// This plan, or one with rules that leave nobody out. Also protects a caller that never opened the lobby.
    pub(crate) fn fitted(&self, seats: usize) -> Result<Self, String> {
        // One player may play everything: Forge to build, and a versus map to look around on it.
        if !(1..=4).contains(&seats) {
            return Err(LaunchProblem::WrongCount.to_string());
        }
        if seats == 1 && self.rule().file == REACH_VERSUS {
            return Err(
                "This variant needs two players. Choose another one, or let a friend join.".into(),
            );
        }
        let mut plan = self.clone();
        if seats == 4 && plan.classic_juggernaut() && plan.rule().file == TWO_ON_ONE {
            plan.set_party_size(seats);
            if plan.rule().file == TWO_ON_ONE {
                return Err("Choose a Juggernaut variant that fits four players.".to_owned());
            }
        }
        Ok(plan)
    }
}
