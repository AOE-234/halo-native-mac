//! Two matches to start with: there are no recordings of this engine yet.
use hn_abi::services::{MatchOptions, Title};

fn options(mode: i32, map: i32, variant: Option<&str>) -> MatchOptions {
    MatchOptions {
        title: Title::Halo4,
        mode,
        map,
        players: 2,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: variant.map(Into::into),
        layout: None,
        seed: Some(4660),
    }
}

/// The first mission, Dawn.
pub fn dawn_2p() -> MatchOptions {
    options(1, 104, None)
}
/// Slayer on Haven.
pub fn haven_slayer_2p() -> MatchOptions {
    options(3, 118, Some("game_variants/H4_SLAYER_132.bin"))
}
