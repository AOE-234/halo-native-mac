//! Halo 2 Anniversary multiplayer (`groundhog.dll`), Halo 4's twin. What the two share is in `hn-h4`: the menu reader,
//! the Windows functions and XAudio 2.7.
//!
//! * [`RULES`]: what `hn-mcc` has to know about this engine. The start options are `hn_mcc::options` with these rules.
//! * [`files`]: the engine and its companion, by checksum, and their image slots.
//! * [`clock`]: how many game steps have passed.
//! * [`loaded`]: the match begins as soon as its map is there.
//! * [`pace`]: 60 game steps in each real second.
//! * [`maps`]: every map, by the engine's own number.
//! * [`install`]: the Windows functions, the twins' and its one more.
pub mod clock;
pub mod files;
pub mod loaded;
pub mod maps;
pub mod pace;
pub mod shortcuts;
pub mod unpack;
pub mod vorbis;

use hn_abi::{
    HostFunction, host_fn, host_table,
    services::{MatchOptions, Title},
};
use hn_h4::{files::GameFile, menu::Menu};
use hn_mcc::{EngineRules, ModeRules};
use std::path::Path;

pub use hn_h4::{shims, xaudio27};

pub static RULES: EngineRules = EngineRules {
    title: Title::Groundhog,
    folder: "groundhog",
    // Multiplayer and Forge only.
    modes: &[ModeRules {
        mode: 3,
        fewest: 1,
        most: 4,
        names_campaign: false,
        needs_variant: true,
        leave_ms: 850,
    }],
    editor_kind: 1,
    classic: false,
    second_colours: None,
    campaign_group: 2,
    before_start: hn_coop::before_start,
};

/// Halo Couch's menu, this engine's part.
pub fn menu(json: &Path) -> hn_abi::HostResult<Menu> {
    Menu::read(json, &RULES, &maps::MAPS)
}

/// A match to start with: there are no recordings of this engine yet. Team Slayer on Lockdown.
pub fn lockdown_slayer_2p() -> MatchOptions {
    MatchOptions {
        title: Title::Groundhog,
        mode: 3,
        map: 155,
        players: 2,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: Some("game_variants/H2A_100_100_Slayer_BASE_TeamSlayer_137.bin".into()),
        layout: None,
        seed: Some(4660),
    }
}

/// The one file of the engine, then its companion.
pub const FILES: [GameFile; 2] = [files::ENGINE, hn_h4::files::BINK];

host_fn! {
    /// The language of the menus and the sound.
    fn GetUserDefaultLocaleName(to: *mut u16, room: i32) -> i32 {
        const NAME: [u16; 6] = [b'e' as u16, b'n' as u16, b'-' as u16, b'U' as u16, b'S' as u16, 0];
        if to.is_null() || room < NAME.len() as i32 {
            return 0;
        }
        // SAFETY: the game's buffer, with room.
        unsafe { std::ptr::copy_nonoverlapping(NAME.as_ptr(), to, NAME.len()) };
        NAME.len() as i32
    }
}

pub static KERNEL32: &[HostFunction] = host_table! { "KERNEL32.dll": GetUserDefaultLocaleName };

/// Every Windows function this crate and the shared one add. Before any image is loaded.
pub fn install() {
    shims::install();
    hn_win32::provide(KERNEL32);
}
