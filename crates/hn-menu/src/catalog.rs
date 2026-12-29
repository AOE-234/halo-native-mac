//! Halo Couch's game list, `Content.json`, and the settings saved beside it. Ported from its `catalog` crate. Halo Couch's
//! files are still read; what they have and this app has not (a windowed display, a frame rate counter) is skipped.
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

pub const ENGINES: [&str; 7] = [
    "halo1",
    "halo2",
    "groundhog",
    "halo3",
    "halo3odst",
    "halo4",
    "haloreach",
];
pub type Creations = HashMap<String, Vec<Layout>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionData {
    pub games: Vec<Title>,
    /// What the games themselves refuse. Without it everything in the list counts as playable.
    #[serde(skip)]
    pub fits: Option<Arc<crate::Fits>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Title {
    pub id: String,
    pub name: String,
    pub short: String,
    pub modes: Vec<Mode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub mode: i32,
    pub rules: Vec<Rule>,
    pub maps: Vec<Level>,
}
impl Mode {
    pub fn is_ops(&self) -> bool {
        self.mode == 2
    }
    pub fn is_coop(&self) -> bool {
        matches!(self.mode, 1 | 2 | 5)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub name: String,
    pub detail: String,
    pub file: String,
    pub team: bool,
    pub extra: bool,
    pub maps: Vec<String>,
    pub mission: i32,
    pub layout: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_maps: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layouts: Option<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level {
    pub key: String,
    pub id: i32,
    pub insertion: i32,
    pub name: String,
    pub layouts: Vec<Layout>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub file: String,
    pub extra: bool,
}
impl Layout {
    /// The map as it comes.
    pub(crate) fn original() -> Self {
        Self {
            name: "Original".into(),
            file: String::new(),
            extra: false,
        }
    }
    pub fn personal(&self) -> bool {
        self.file.starts_with("Creations/")
    }
}

impl CollectionData {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let bytes = std::fs::read(path.as_ref())
            .map_err(|e| format!("{}: {e}", path.as_ref().display()))?;
        Self::from_slice(&bytes)
    }
    pub fn from_slice(bytes: &[u8]) -> Result<Self, String> {
        let data: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        data.validate()?;
        Ok(data)
    }
    pub fn validate(&self) -> Result<(), String> {
        let titles: HashSet<_> = self.games.iter().map(|g| g.id.as_str()).collect();
        let valid = self.games.len() == ENGINES.len()
            && titles == HashSet::from(ENGINES)
            && self.games.iter().all(|g| {
                !g.modes.is_empty()
                    && g.modes.iter().all(|m| {
                        let keys: HashSet<_> = m.maps.iter().map(|l| &l.key).collect();
                        !m.rules.is_empty()
                            && !keys.is_empty()
                            && m.rules.iter().all(|r| {
                                r.maps.is_empty() || r.maps.iter().any(|key| keys.contains(key))
                            })
                    })
            });
        if valid {
            Ok(())
        } else {
            Err(LaunchProblem::InvalidCollection.to_string())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchProblem {
    InvalidCollection,
    WrongCount,
}
impl fmt::Display for LaunchProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCollection => {
                f.write_str("The game list is incomplete. Keep the app and its library together.")
            }
            Self::WrongCount => f.write_str("Press A or × on a controller to join first."),
        }
    }
}
impl std::error::Error for LaunchProblem {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PadStyle {
    pub invert: bool,
    pub sensitivity: i32,
    pub vibration: bool,
    pub swap_sticks: bool,
    pub swap_shoulders: bool,
    // Older saves get the new scope binding without rewriting any existing field.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub classic_scope: bool,
    pub dead_zone: i32,
}
impl Default for PadStyle {
    fn default() -> Self {
        Self {
            invert: false,
            sensitivity: 100,
            vibration: true,
            swap_sticks: false,
            swap_shoulders: false,
            classic_scope: false,
            dead_zone: 0,
        }
    }
}

// A legacy save could store a negative Swift Int for an invalid selection.
// Keep it invalid until normalize() restores the field-specific default.
fn read_index<'de, D: Deserializer<'de>>(de: D) -> Result<usize, D::Error> {
    Ok(usize::try_from(i64::deserialize(de)?).unwrap_or(usize::MAX))
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    #[serde(deserialize_with = "read_index")]
    pub resolution: usize,
    #[serde(deserialize_with = "read_index")]
    pub quality: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<i32>,
    pub volume: i32,
    /// The Mac's speakers instead of a screen's, which may have none.
    #[serde(skip_serializing_if = "is_off")]
    pub speakers: bool,
    pub fov: i32,
    #[serde(deserialize_with = "read_index")]
    pub difficulty: usize,
    pub more: bool,
    pub pads: Vec<PadStyle>,
    /// Bits of [`SKULLS`](crate::SKULLS), for campaigns. Each game uses the ones it has.
    #[serde(skip_serializing_if = "is_zero")]
    pub skulls: u64,
}
fn is_off(on: &bool) -> bool {
    !on
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}
impl Default for Options {
    fn default() -> Self {
        Self {
            resolution: 0,
            quality: 1,
            fps: None,
            volume: 75,
            speakers: false,
            fov: 78,
            difficulty: 1,
            more: false,
            pads: vec![PadStyle::default(); 4],
            skulls: 0,
        }
    }
}
impl Options {
    pub const RESOLUTIONS: [&'static str; 6] = [
        "Automatic",
        "1280 × 720",
        "1600 × 900",
        "1920 × 1080",
        "2560 × 1440",
        "3840 × 2160",
    ];
    pub const QUALITY_NAMES: [&'static str; 3] = ["Performance", "Balanced", "Enhanced"];
    pub const DIFFICULTIES: [&'static str; 4] = ["Easy", "Normal", "Heroic", "Legendary"];
    pub const WIDTHS: [usize; 6] = [0, 1280, 1600, 1920, 2560, 3840];
    pub fn normalize(&mut self) {
        if self.resolution >= Self::RESOLUTIONS.len() {
            self.resolution = 0
        }
        if self.quality >= Self::QUALITY_NAMES.len() {
            self.quality = 1
        }
        if !matches!(self.fps, Some(60 | 120)) {
            self.fps = None
        }
        if self.difficulty >= Self::DIFFICULTIES.len() {
            self.difficulty = 1
        }
        self.volume = self.volume.clamp(0, 100);
        self.fov = self.fov.clamp(60, 110);
        if self.pads.len() != 4 {
            self.pads = vec![PadStyle::default(); 4];
        }
        for p in &mut self.pads {
            p.sensitivity = p.sensitivity.clamp(50, 200);
            p.dead_zone = p.dead_zone.clamp(0, 30);
        }
    }
    /// The size the game draws at. Halo Couch's automatic size stopped at 1920 and went down with more players, because
    /// translating cost time. Here it is what the screen can show, up to 4K.
    pub fn render_size(&self, screen_width: usize, screen_height: usize) -> (usize, usize) {
        let chosen = Self::WIDTHS.get(self.resolution).copied().unwrap_or(0);
        let w = if chosen == 0 { 3840 } else { chosen };
        let max_width = screen_width
            .min(screen_height.saturating_mul(16) / 9)
            .max(640);
        let width = (w.min(max_width) / 16 * 16).max(640);
        (width, width * 9 / 16)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedChoice {
    pub game: String,
    pub mode: String,
    pub rule: String,
    pub map: String,
    pub layout: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MatchField {
    Mode,
    #[serde(rename = "Variant")]
    Rule,
    Map,
    Layout,
    Difficulty,
    Skulls,
    Teams,
}
impl MatchField {
    pub const fn raw_value(self) -> &'static str {
        match self {
            Self::Mode => "Mode",
            Self::Rule => "Variant",
            Self::Map => "Map",
            Self::Layout => "Layout",
            Self::Difficulty => "Difficulty",
            Self::Skulls => "Skulls",
            Self::Teams => "Teams",
        }
    }
}
impl fmt::Display for MatchField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.raw_value())
    }
}

pub(crate) fn volume_words(volume: i32) -> String {
    match volume {
        0 => "Muted".into(),
        v => format!("{v}%"),
    }
}
