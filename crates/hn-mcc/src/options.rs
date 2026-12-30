//! The start options: checked, then written as the block of bytes an engine reads. Offsets are those of today's host
//! (`referee/host/src/engine.rs`). `crates/hn-h3/tests` runs that file itself beside this one and compares every byte.
use crate::{
    EngineRules,
    engine::Object,
    folders::{Folders, valid_asset},
};
use hn_abi::{HostError, HostResult, services::MatchOptions};

pub const BLOCK_SIZE: usize = 0x2bf30;
/// Where a rule file's own part begins: its kind, then its data.
pub(crate) const VARIANT: usize = 0x300;

/// Player 1. The others count up from here.
pub(crate) const FIRST_PLAYER: u64 = 0x0009_0000_0000_0100;
/// This Mac, the only machine in any match.
pub(crate) const MACHINE: u64 = 0x434f_5543_4800_0001;
const PLACES: usize = 16;

/// Picture, sound and view. The engine asks for these; they are not part of the block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub width: u32,
    pub height: u32,
    /// 0 to 2.
    pub quality: u8,
    /// Pictures between game steps too.
    pub smooth: bool,
    pub wait_for_screen: bool,
    /// Degrees.
    pub field_of_view: u32,
    /// 0 to 100. `None` is silent, speech included.
    pub volume: Option<u8>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            quality: 1,
            smooth: true,
            wait_for_screen: true,
            field_of_view: 78,
            volume: Some(80),
        }
    }
}

/// What [`MatchOptions`] does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub settings: Settings,
    /// Each player's team, 0 to 7. `None` for everyone alone; empty puts them in teams 0 and 1 in turn.
    pub teams: Option<Vec<u8>>,
    /// What the players are called. Without a name it is "Player 1" to "Player 4".
    pub names: Vec<Option<String>>,
}

/// What a match can go on from, and the campaign's skulls. Empty for an ordinary start. The places in the block were first
/// read in `installation08` (`s_game_options`; MIT, but its licence names no owner), and then again in Halo 3's own code.
/// Nothing is copied from there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// Bits as in the collection's own menu.
    pub skulls: u64,
    /// A saved game, byte for byte as the engine handed it over.
    pub saved_game: Option<Vec<u8>>,
    /// A film, by the engine's own path (`C:\...`). It has its map, mode and rules inside.
    pub film: Option<String>,
}

/// Places of [`Extra`] in the block.
pub(crate) const SKULLS: usize = 0x48;
pub(crate) const SAVED_GAME_SIZE: usize = 0x2bf10;
pub(crate) const SAVED_GAME: usize = 0x2bf18;
pub(crate) const FILM: usize = 0x2bf20;

impl Table {
    pub(crate) fn name(&self, player: usize) -> String {
        let own = self.names.get(player).cloned().flatten();
        own.unwrap_or_else(|| format!("Player {}", player + 1))
    }
    fn team(&self, player: usize, players: usize) -> i32 {
        match &self.teams {
            _ if player >= players => -1,
            None => 0,
            Some(order) => order.get(player).map_or((player % 2) as i32, |&t| t.into()),
        }
    }
}

fn wrong<T>(what: &str) -> HostResult<T> {
    Err(HostError(format!("unsupported match settings: {what}")))
}

/// The start of the name of every layout saved for this map.
pub fn creation_prefix(rules: &EngineRules, map: i32) -> String {
    format!("Creations/{}-{map}-", rules.folder)
}

/// Is this the name of a layout that was saved for this map? `Creations/ENGINE-MAP-NUMBER-NUMBER.mvar`.
pub(crate) fn valid_creation(rules: &EngineRules, map: i32, name: &str) -> bool {
    let number = |s: &str| {
        (1..=10).contains(&s.len())
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u32>().is_ok()
    };
    name.strip_prefix(&creation_prefix(rules, map))
        .and_then(|rest| rest.strip_suffix(".mvar"))
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(a, b)| number(a) && number(b))
}

/// The same limits as today's host.
pub fn check(rules: &EngineRules, options: &MatchOptions, table: &Table) -> HostResult<()> {
    let s = &table.settings;
    if options.title != rules.title {
        return wrong("another engine is loaded");
    }
    let Some(mode) = rules.mode(options.mode) else {
        return wrong("mode");
    };
    if !(mode.fewest..=mode.most).contains(&options.players) {
        return wrong("number of players");
    }
    if mode.needs_variant && options.variant.is_none() {
        return wrong("this mode needs a rule file");
    }
    if !options.variant.iter().all(|name| valid_asset(name)) {
        return wrong("name of the rule file");
    }
    if let Some(name) = &options.layout {
        let saved = name.starts_with("Creations/");
        if !valid_asset(name) || (saved && !valid_creation(rules, options.map, name)) {
            return wrong("name of the layout");
        }
    }
    if options.seed == Some(0) {
        return wrong("a seed of 0 would mean the clock");
    }
    let teams_fit = table.teams.as_ref().is_none_or(|t| {
        t.is_empty() || (t.len() == options.players as usize && t.iter().all(|&team| team < 8))
    });
    for (fine, what) in [
        ((0..=230).contains(&options.map), "map"),
        ((-1..=50).contains(&options.mission), "mission"),
        ((0..=30).contains(&options.insertion), "starting point"),
        ((0..=3).contains(&options.difficulty), "difficulty"),
        (teams_fit, "teams"),
        ((640..=5120).contains(&s.width), "width"),
        ((360..=2880).contains(&s.height), "height"),
        (s.quality <= 2, "quality"),
        ((60..=110).contains(&s.field_of_view), "field of view"),
        (s.volume.is_none_or(|v| v <= 100), "volume"),
    ] {
        if !fine {
            return wrong(what);
        }
    }
    Ok(())
}

/// What the block needs from files. Read before a thread is started, so that a missing one is an ordinary error.
pub(crate) struct Assets {
    variant: Option<Vec<u8>>,
    layout: Option<Vec<u8>>,
}

impl Assets {
    pub(crate) fn variant(&self) -> Option<&[u8]> {
        self.variant.as_deref()
    }
    pub(crate) fn read(
        rules: &EngineRules,
        options: &MatchOptions,
        folders: &Folders,
    ) -> HostResult<Self> {
        let variant = options.variant.as_ref();
        // As today, a layout counts only where the engine takes one.
        let layout = options
            .layout
            .as_ref()
            .filter(|_| options.mode == 3 && !rules.classic);
        Ok(Self {
            variant: variant
                .map(|name| folders.asset(rules.folder, name))
                .transpose()?,
            layout: layout
                .map(|name| match name.starts_with("Creations/") {
                    true => folders.creation(name),
                    false => folders.asset(rules.folder, name),
                })
                .transpose()?,
        })
    }
}

/// `{ number, part, flags, extra }`, 16 bytes.
fn map_id(number: i32, part: u16, flags: u16) -> [u8; 16] {
    let mut id = [0; 16];
    id[..4].copy_from_slice(&number.to_le_bytes());
    id[4..6].copy_from_slice(&part.to_le_bytes());
    id[6..8].copy_from_slice(&flags.to_le_bytes());
    id
}
fn level_id(map: i32) -> [u8; 16] {
    map_id(map, 0, 0x8888)
}

/// Everything before [`VARIANT`], which is ours. The rest is written by the engine's own reader of rule and layout files.
pub fn header(
    rules: &EngineRules,
    options: &MatchOptions,
    table: &Table,
    seed: u64,
) -> [u8; VARIANT] {
    let mut block = [0; VARIANT];
    let mut set = |at: usize, value: &[u8]| block[at..at + value.len()].copy_from_slice(value);
    let players = options.players as usize;

    set(0x00, &0x0308u16.to_le_bytes());
    set(0x02, &[0x18, 16, 3]);
    set(0x0a, &[60]); // game steps per second
    set(0x0c, &options.mode.to_le_bytes());
    set(0x10, &options.map.to_le_bytes());
    set(0x14, &level_id(options.map));
    if rules.mode(options.mode).is_some_and(|m| m.names_campaign) {
        set(0x24, &map_id(1, 1, 0x1111));
    }
    set(0x34, &options.difficulty.to_le_bytes());
    set(0x3c, &options.insertion.to_le_bytes());
    set(0x44, &(options.mission as u16).to_le_bytes());
    set(0x50, &seed.to_le_bytes());
    set(0x58, &MACHINE.to_le_bytes());
    set(0x60, &MACHINE.to_le_bytes());
    set(0xe8, &1i32.to_le_bytes()); // machines
    for i in 0..PLACES {
        let at = 0xf0 + 0x20 * i;
        let here = i < players;
        if here {
            set(at, &(FIRST_PLAYER + i as u64).to_le_bytes());
            set(at + 8, &MACHINE.to_le_bytes());
        }
        set(at + 16, &table.team(i, players).to_le_bytes());
        set(
            at + 20,
            &(if here { options.players } else { 0 }).to_le_bytes(),
        );
        set(at + 24, &(if here { 0i32 } else { -1 }).to_le_bytes());
        set(at + 28, &(-1i32).to_le_bytes());
    }
    set(0x2f0, &options.players.to_le_bytes());
    block
}

/// Fills a block, and says whether the match is Forge.
///
/// # Safety
/// `block` has [`BLOCK_SIZE`] bytes of zeroes, on a 64-byte line, that nobody else uses.
pub(crate) unsafe fn write(
    block: *mut u8,
    rules: &EngineRules,
    options: &MatchOptions,
    table: &Table,
    seed: u64,
    assets: &Assets,
    access: Object<'_>,
) -> HostResult<bool> {
    let start = header(rules, options, table, seed);
    // SAFETY: the caller's promise. The engine writes into the same block below, so there is no reference to it.
    unsafe { block.copy_from_nonoverlapping(start.as_ptr(), start.len()) };
    // SAFETY: as above.
    let kind = || unsafe { block.add(VARIANT).cast::<i32>().read_unaligned() };

    if let (Some(name), Some(bytes)) = (&options.variant, &assets.variant) {
        let variant = access.parse(bytes, false);
        if !variant.exists() {
            return Err(HostError(format!(
                "the engine refuses the rule file {name}"
            )));
        }
        variant.write_to(block);
        note!("rule file {name}, kind {}", kind());
    }
    if rules.classic {
        // These two engines' rule files overwrite the mode and the map.
        // SAFETY: inside the block.
        unsafe {
            block
                .add(0x0c)
                .copy_from_nonoverlapping(start[0x0c..].as_ptr(), 0x24 - 0x0c);
        }
        return Ok(false);
    }
    if options.mode != 3 {
        return Ok(false);
    }
    let (name, layout) = match (&options.layout, &assets.layout) {
        (Some(name), Some(bytes)) => (name.as_str(), access.parse(bytes, true)),
        _ => (
            "of the map itself",
            access.default_layout(&level_id(options.map)),
        ),
    };
    if !layout.exists() {
        return Err(HostError(format!(
            "the engine refuses the layout {name} for map {}",
            options.map
        )));
    }
    if name.starts_with("Creations/") && layout.map() != Some(options.map) {
        return Err(HostError(format!("{name} belongs to another map")));
    }
    let editor = kind() == rules.editor_kind;
    layout.write_to(block);
    note!("map {}, layout {name}", options.map);
    Ok(editor)
}

pub(crate) const PROFILE_SIZE: usize = 0xc00;

/// What the engine reads about one player: view, colours, controls and sound.
pub fn profile(rules: &EngineRules, settings: &Settings, player: usize) -> [u8; PROFILE_SIZE] {
    const COLOURS: [i32; 4] = [1, 4, 8, 12];
    let mut p = [0; PROFILE_SIZE];
    let mut set = |at: usize, value: [u8; 4]| p[at..at + 4].copy_from_slice(&value);
    let (first, second) = (COLOURS[player % 4], COLOURS[(player + 1) % 4]);
    set(0x14, settings.field_of_view.to_le_bytes());
    set(0x18, settings.field_of_view.to_le_bytes());
    set(0x2c, first.to_le_bytes());
    set(0x30, second.to_le_bytes());
    set(0x34, first.to_le_bytes());
    if let Some(from) = rules.second_colours {
        set(0x98, (from + first).to_le_bytes());
        set(0x9c, (from + second).to_le_bytes());
    }
    // Dead zones, then how fast the view turns.
    set(0x1b8, 0.10f32.to_le_bytes());
    set(0x1bc, 0.12f32.to_le_bytes());
    set(0x1c0, 1.0f32.to_le_bytes());
    set(0x1c4, 1.0f32.to_le_bytes());
    if let Some(volume) = settings.volume {
        set(0xa5c, (f32::from(volume) * 0.01).to_le_bytes());
        set(0xa60, 0.65f32.to_le_bytes());
        set(0xa64, 1.0f32.to_le_bytes());
    }
    p[0x1b5] = 4;
    p[0x1b6] = 4;
    p[0x1d8] = 1;
    p
}

pub(crate) const PICTURE_SIZE: usize = 0x170;

/// The engine's own picture settings.
pub fn picture(settings: &Settings) -> [u8; PICTURE_SIZE] {
    let mut p = [0; PICTURE_SIZE];
    p[..4].copy_from_slice(&settings.width.to_le_bytes());
    p[4..8].copy_from_slice(&settings.height.to_le_bytes());
    p[8..16].fill(settings.quality);
    p[16] = 1;
    p[17] = 1;
    p[19] = 1;
    p[20] = settings.wait_for_screen.into();
    p[21] = settings.smooth.into();
    p
}
