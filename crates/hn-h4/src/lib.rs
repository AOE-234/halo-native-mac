//! Halo 4 only. What all seven engines share is in `hn-mcc`; what Halo 4 shares with its twin, Halo 2 Anniversary
//! multiplayer (`hn-groundhog`), is here too: [`menu`], [`shims`], [`xaudio27`] and [`direct3d11_1`].
//!
//! * [`RULES`]: what `hn-mcc` has to know about this engine. The start options are `hn_mcc::options` with these rules.
//! * [`files`]: the engine and its companion, by checksum, and their image slots.
//! * [`clock`]: how many game steps have passed.
//! * [`loaded`]: the match begins as soon as its map is there.
//! * [`pace`]: 60 game steps in each real second.
//! * [`maps`]: every map, by the engine's own number.
//! * [`menu`]: what the player can choose, from Halo Couch's `Content.json`.
//!
//! Three and four players in the campaign and in Spartan Ops, and the late join on Dawn, are `hn-coop`'s.
mod block_copies;
pub mod clock;
mod depth_views;
pub mod direct3d11_1;
pub mod files;
pub mod loaded;
pub mod maps;
pub mod menu;
pub mod pace;
pub mod presets;
pub mod shims;
pub mod shortcuts;
mod timers;
pub mod unpack;
pub mod vorbis;
pub mod xaudio27;

use hn_abi::services::Title;
use hn_mcc::{EngineRules, LAST_CHECKPOINT_MS, ModeRules};

const fn mode(mode: i32, fewest: u32, names_campaign: bool, needs_variant: bool) -> ModeRules {
    ModeRules {
        mode,
        fewest,
        most: 4,
        names_campaign,
        needs_variant,
        // As today's host: the two story modes may take much longer to end. A mission's last checkpoint comes
        // 2 s later by its own clock, which a busy Mac may take long for.
        leave_ms: match mode {
            1 => LAST_CHECKPOINT_MS,
            _ if needs_variant => 850,
            _ => 3500,
        },
    }
}

pub static RULES: EngineRules = EngineRules {
    title: Title::Halo4,
    folder: "halo4",
    // Campaign, Spartan Ops, multiplayer and Forge.
    modes: &[
        mode(1, 1, true, false),
        mode(2, 1, true, false),
        mode(3, 1, false, true),
    ],
    editor_kind: 1,
    classic: false,
    second_colours: None,
    campaign_group: 2,
    before_start: hn_coop::before_start,
};
