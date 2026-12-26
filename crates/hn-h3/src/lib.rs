//! Halo 3 only. Everything the seven engines share is in `hn-mcc`.
//!
//! * [`RULES`]: what `hn-mcc` has to know about this engine.
//! * [`files`]: the engine and its companion files, by checksum.
//! * [`maps`]: every map, by the engine's own number.
//! * [`clock`]: how many game steps have passed.
//! * [`menu`]: what the user can choose, from Halo Couch's `Content.json`.
//! * [`listing`]: the engine's reading of its 716 rule and layout files, compared with today's.
//! * [`presets`]: the three matches the referee has recorded.
//! * [`group`]: three and four players in the campaign.
//! * [`pace`]: 60 game steps in a real second.
//! * [`uploads`]: the textures that are copied into, for the warm-up.
//!
//! The engine reads the start block's skulls, saved game and film (`hn_mcc::options`) at `halo3+a486`, `+a556` and `+aab7`.
pub mod clock;
pub mod files;
pub mod group;
pub mod listing;
pub mod maps;
pub mod menu;
pub mod pace;
pub mod presets;
pub mod shortcuts;
pub mod unpack;
pub mod uploads;

use hn_abi::services::Title;
use hn_mcc::{EngineRules, ModeRules};

pub static RULES: EngineRules = EngineRules {
    title: Title::Halo3,
    folder: "halo3",
    modes: &[
        ModeRules {
            mode: 1,
            fewest: 1,
            most: 4,
            names_campaign: true,
            needs_variant: false,
            leave_ms: 3500,
        },
        ModeRules {
            mode: 3,
            fewest: 1,
            most: 4,
            names_campaign: false,
            needs_variant: true,
            // It shows its results for 8.6 seconds and finishes the film then. With the 850 of today's host the film
            // stays an unfinished `.temp`, which no menu lists.
            leave_ms: 12_000,
        },
    ],
    editor_kind: 5,
    classic: false,
    second_colours: None,
    campaign_group: 2,
    before_start: hn_coop::before_start,
};
