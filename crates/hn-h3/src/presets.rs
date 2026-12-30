//! The three matches the referee has recorded, with the same start options (`build/step0-reference/captures`).
use hn_abi::services::{MatchOptions, Title};
use hn_mcc::{Settings, Table};

/// The seed of every recording.
const SEED: u64 = 4660;

fn recorded(mode: i32, map: i32, players: u32, variant: Option<&str>) -> (MatchOptions, Table) {
    let options = MatchOptions {
        title: Title::Halo3,
        mode,
        map,
        players,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: variant.map(Into::into),
        layout: None,
        seed: Some(SEED),
    };
    let settings = Settings {
        width: 1280,
        height: 720,
        quality: 1,
        smooth: false,
        wait_for_screen: true,
        field_of_view: 78,
        volume: None,
    };
    let table = Table {
        settings,
        teams: None,
        names: vec![],
    };
    (options, table)
}

const SLAYER: Option<&str> = Some("game_variants/slayer-0_010.bin");

pub fn guardian_2p() -> (MatchOptions, Table) {
    recorded(3, 81, 2, SLAYER)
}
pub fn valhalla_4p() -> (MatchOptions, Table) {
    recorded(3, 89, 4, SLAYER)
}
pub fn the_storm_2p() -> (MatchOptions, Table) {
    recorded(1, 73, 2, None)
}
