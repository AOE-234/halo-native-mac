//! Halo 3: ODST only. Everything the seven engines share is in `hn-mcc`.
//!
//! * [`RULES`] and [`start_block`]: what `hn-mcc` has to know about this engine, and the start options for a match.
//! * [`files`]: the engine and its companion files, by checksum.
//! * [`maps`]: every map, by the engine's own number.
//! * [`menu`]: what can be chosen, from Halo Couch's `Content.json`.
//! * [`loaded`]: the match begins as soon as its map is there.
//! * [`pace`]: 60 game steps in each real second.
//! * [`unpack`]: the function that unpacks files, which may run without the turn.
//! * [`imports`]: the Windows functions this engine asks for and Halo 3 does not.
pub mod files;
pub mod imports;
pub mod loaded;
pub mod maps;
/// Halo 3's reader of the menu, which takes the game from [`RULES`].
#[path = "../../hn-h3/src/menu.rs"]
pub mod menu;
pub mod pace;
pub mod unpack;

use hn_abi::services::{MatchOptions, Title};
use hn_abi::{HostError, HostResult};
use hn_mcc::{EngineRules, LAST_CHECKPOINT_MS, ModeRules, Table, options};

pub static RULES: EngineRules = EngineRules {
    title: Title::Halo3Odst,
    folder: "halo3odst",
    modes: &[
        ModeRules {
            mode: 1,
            fewest: 1,
            most: 4,
            names_campaign: true,
            needs_variant: false,
            // Its last checkpoint comes after 120 steps, which a busy Mac may take long for. As a rule it ends in 2 s.
            leave_ms: LAST_CHECKPOINT_MS,
        },
        ModeRules {
            mode: 5,
            fewest: 1,
            most: 4,
            names_campaign: false,
            needs_variant: true,
            leave_ms: 850,
        },
    ],
    editor_kind: 1,
    classic: false,
    second_colours: None,
    campaign_group: 2,
    before_start: hn_coop::before_start,
};

/// Every texture size the maps copy into while they load and in the first five seconds: the nine of [`maps::MAPS`] and
/// the two map files that are not in the list. Recorded with `boot_odst_reach --record-uploads`: format, width, height,
/// number of levels, and the levels as bits.
pub const UPLOADS: &str = include_str!("uploads.txt");

/// Checks a choice, then writes the part of the start options that is ours. The engine writes the rest from the rule and
/// layout files (`hn-mcc` does both when a match starts).
pub fn start_block(choice: &MatchOptions, table: &Table, seed: u64) -> HostResult<[u8; 0x300]> {
    options::check(&RULES, choice, table)?;
    if maps::map(choice.map).is_none() {
        return Err(HostError(format!("Halo 3: ODST has no map {}", choice.map)));
    }
    Ok(options::header(&RULES, choice, table, seed))
}

/// The menu for this game.
pub fn read_menu(json: &[u8]) -> HostResult<menu::Menu> {
    menu::Menu::parse(json).map_err(|e| HostError(e.0.replace("Halo 3", "Halo 3: ODST")))
}

#[cfg(test)]
mod tests;
