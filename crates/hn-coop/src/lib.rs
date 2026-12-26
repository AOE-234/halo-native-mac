//! Three or four players in a campaign or in Spartan Ops, which Windows' collection limits to two on one machine.
//!
//! * `rules.txt`, [`rules`]: what changes in each engine. `convert/coop.py` builds both forms of those functions in.
//! * [`hn_coop_large_group`]: which form runs. The converted engines ask this at the start of each such function.
//! * [`arrival`]: Halo 4's "Dawn", where the last two of four players join when the map runs.
//!
//! Call [`before_start`] before every match of every engine, also after one that did not start. Nothing is ever changed in
//! an engine's code or data. The rules are WinterSquire's Alpha Ring (MIT), by way of Halo Couch.
pub mod arrival;
mod rules;

pub use rules::{Rule, rules};

use hn_abi::services::MatchOptions;
use std::sync::atomic::{AtomicBool, Ordering::*};

static LARGE: AtomicBool = AtomicBool::new(false);

/// For the match that starts next. mode: the engine's own number, 1 for a campaign and 2 for Spartan Ops.
pub fn set_coop_large_group(mode: u32, players: u32) {
    LARGE.store(matches!(mode, 1 | 2) && players > 2, Release);
}

/// 1 when the match has more than two players in a campaign or in Spartan Ops, otherwise 0.
#[unsafe(no_mangle)]
pub extern "C" fn hn_coop_large_group() -> u8 {
    LARGE.load(Acquire).into()
}

/// Everything here for the match that starts next: its size, and who has to wait. Fits `EngineRules::before_start`.
pub fn before_start(options: &MatchOptions) {
    set_coop_large_group(options.mode.try_into().unwrap_or(0), options.players);
    arrival::before_start(options);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::services::Title;
    use std::sync::Mutex;

    /// Tests run side by side, and there is one answer for the whole program.
    static ALONE: Mutex<()> = Mutex::new(());

    pub(crate) fn options(title: Title, mode: i32, map: i32, players: u32) -> MatchOptions {
        MatchOptions {
            title,
            mode,
            map,
            players,
            difficulty: 1,
            insertion: 0,
            mission: -1,
            variant: None,
            layout: None,
            seed: None,
        }
    }

    #[test]
    fn only_three_or_four_in_a_campaign_or_spartan_ops() {
        let _alone = ALONE.lock().unwrap();
        for mode in 0..=9 {
            for players in 0..=4 {
                set_coop_large_group(mode, players);
                let wanted = (mode == 1 || mode == 2) && players >= 3;
                assert_eq!(
                    hn_coop_large_group(),
                    wanted.into(),
                    "mode {mode}, {players} players"
                );
            }
        }
        set_coop_large_group(u32::MAX, 4);
        assert_eq!(hn_coop_large_group(), 0);
    }

    #[test]
    fn every_match_sets_it_again() {
        let _alone = ALONE.lock().unwrap();
        before_start(&options(Title::Halo4, 1, 104, 4));
        assert_eq!(hn_coop_large_group(), 1);
        assert!(!arrival::may_join(2, || 0));
        before_start(&options(Title::Halo4, 3, 104, 4));
        assert_eq!(hn_coop_large_group(), 0);
        assert!(arrival::may_join(2, || unreachable!()));
        before_start(&options(Title::Halo2, -1, 0, 4));
        assert_eq!(hn_coop_large_group(), 0);
    }
}
