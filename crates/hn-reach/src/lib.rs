//! Halo: Reach only. Everything the seven engines share is in `hn-mcc`.
//!
//! * [`RULES`] and [`start_block`]: what `hn-mcc` has to know about this engine, and the start options for a match.
//! * [`files`]: the engine and its companion files, by checksum.
//! * [`maps`]: every map, by the engine's own number.
//! * [`menu`]: what can be chosen, from Halo Couch's `Content.json`.
//! * [`loaded`]: the match begins as soon as its map is there.
//! * [`pace`]: 60 game steps in each real second.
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
    title: Title::HaloReach,
    folder: "haloreach",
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
            mode: 3,
            fewest: 1,
            most: 4,
            names_campaign: false,
            needs_variant: true,
            leave_ms: 850,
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
    second_colours: Some(0xca),
    campaign_group: 2,
    before_start: hn_coop::before_start,
};

/// What [`EngineRules`] cannot say: this rule file is two sides of firefight and needs two players.
const TWO_SIDES: &str = "game_variants/hr_ff_versus_2turns.bin";

/// Every texture size the 42 maps copy into while they load and in the first five seconds, recorded with
/// `boot_odst_reach --record-uploads`: format, width, height, number of levels, and the levels as bits.
pub const UPLOADS: &str = include_str!("uploads.txt");

/// Checks a choice, then writes the part of the start options that is ours. The engine writes the rest from the rule and
/// layout files (`hn-mcc` does both when a match starts).
pub fn start_block(choice: &MatchOptions, table: &Table, seed: u64) -> HostResult<[u8; 0x300]> {
    options::check(&RULES, choice, table)?;
    if maps::map(choice.map).is_none() {
        return Err(HostError(format!("Halo: Reach has no map {}", choice.map)));
    }
    let versus = |v: &String| v.eq_ignore_ascii_case(TWO_SIDES);
    if choice.players < 2 && choice.variant.as_ref().is_some_and(versus) {
        return Err(HostError("this rule file needs two players".into()));
    }
    Ok(options::header(&RULES, choice, table, seed))
}

/// The menu for this game.
pub fn read_menu(json: &[u8]) -> HostResult<menu::Menu> {
    menu::Menu::parse(json).map_err(|e| HostError(e.0.replace("Halo 3", "Halo: Reach")))
}

#[cfg(test)]
mod tests;
