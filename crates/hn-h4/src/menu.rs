//! What the player can choose, as Halo Couch's menu has it (`HALO/work/build/Content.json`), and the start options for a choice.
//! Both twins use this; each gives its own rules and maps.
use crate::maps::Map;
use hn_abi::{HostError, HostResult, services::MatchOptions};
use hn_mcc::EngineRules;
use serde::Deserialize;
use std::path::Path;

#[derive(Clone, Debug, Deserialize)]
struct Content {
    games: Vec<Game>,
}
#[derive(Clone, Debug, Deserialize)]
struct Game {
    id: String,
    modes: Vec<Mode>,
}

/// Slayer, Forge, Campaign and so on.
#[derive(Clone, Debug, Deserialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    /// The engine's number, as in [`MatchOptions::mode`].
    pub mode: i32,
    pub rules: Vec<Rule>,
    pub maps: Vec<Level>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub name: String,
    pub detail: String,
    /// Empty for the campaign.
    pub file: String,
    pub team: bool,
    /// Keys of the maps it is for; empty for all of the mode's.
    pub maps: Vec<String>,
    pub mission: i32,
    /// The layout to offer first; empty for the map's own.
    pub layout: String,
    /// The only layouts it is for.
    pub layouts: Option<Vec<String>>,
    /// Keys of the maps it can be played on as they are.
    pub original_maps: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Level {
    pub key: String,
    pub id: i32,
    pub insertion: i32,
    pub name: String,
    pub layouts: Vec<Layout>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Layout {
    pub name: String,
    pub file: String,
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub rules: &'static EngineRules,
    pub modes: Vec<Mode>,
}

impl Menu {
    pub fn parse(json: &[u8], rules: &'static EngineRules, maps: &[Map]) -> HostResult<Self> {
        let content: Content = serde_json::from_slice(json)
            .map_err(|e| HostError(format!("the menu cannot be read: {e}")))?;
        let game = content.games.into_iter().find(|g| g.id == rules.folder);
        let modes = game
            .ok_or_else(|| HostError(format!("the menu has no {}", rules.folder)))?
            .modes;
        for level in modes.iter().flat_map(|m| &m.maps) {
            if !maps.iter().any(|m| m.id == level.id) {
                return Err(HostError(format!(
                    "the menu has an unknown map {}",
                    level.id
                )));
            }
        }
        Ok(Self { rules, modes })
    }

    pub fn read(path: &Path, rules: &'static EngineRules, maps: &[Map]) -> HostResult<Self> {
        let json =
            std::fs::read(path).map_err(|e| HostError(format!("{}: {e}", path.display())))?;
        Self::parse(&json, rules, maps)
    }

    pub fn mode(&self, id: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == id)
    }

    /// The start options for a choice. `layout` is `None` for the map as it is.
    pub fn options(
        &self,
        mode: &Mode,
        rule: &Rule,
        level: &Level,
        layout: Option<&Layout>,
        players: u32,
        difficulty: i32,
    ) -> HostResult<MatchOptions> {
        let fits = rule.fits(level)
            && match layout {
                Some(layout) => {
                    rule.takes(layout) && level.layouts.iter().any(|l| l.file == layout.file)
                }
                None => rule.takes_original(level),
            };
        if !fits {
            return Err(HostError(format!(
                "{} cannot be played there on {}",
                rule.name, level.name
            )));
        }
        Ok(MatchOptions {
            title: self.rules.title,
            mode: mode.mode,
            map: level.id,
            players,
            difficulty,
            insertion: level.insertion,
            mission: rule.mission,
            variant: (!rule.file.is_empty()).then(|| rule.file.clone()),
            layout: layout.map(|l| l.file.clone()),
            seed: None,
        })
    }
}

impl Rule {
    pub fn fits(&self, level: &Level) -> bool {
        self.maps.is_empty() || self.maps.contains(&level.key)
    }

    /// Can it be played on the map as it is, without a layout file?
    pub fn takes_original(&self, level: &Level) -> bool {
        match (&self.original_maps, &self.layouts) {
            (Some(keys), _) => keys.contains(&level.key),
            (None, Some(files)) => files.iter().any(String::is_empty),
            (None, None) => self.layout.is_empty(),
        }
    }

    pub fn takes(&self, layout: &Layout) -> bool {
        self.layouts
            .as_ref()
            .is_none_or(|files| files.contains(&layout.file))
    }
}
