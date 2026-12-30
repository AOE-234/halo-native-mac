//! Halo 4's first mission, "Dawn", can run out of room for the fourth player before its first film. Its own way of joining
//! works once the map runs. So with four players the engine hears of the last two three seconds after that. The lobby, the
//! pads and the numbers of the players are not touched: a pad that is asked for meanwhile answers as always.
//!
//! After Halo Couch's `arrival.rs` and kirklandsig/AlphaRing, `CGameManagerSplitscreen.cpp` (MIT). It answers the engine's
//! own question who sits where, so it needs no hook in the engine, touches no game memory and never waits for the turn.
//! `hn-mcc` has the two places:
//!
//! * `callbacks::stage`: call [`stage`] with the engine's number;
//! * `callbacks::name`: answer 0 when [`may_join`] says no. The engine asks again by itself.
use hn_abi::services::{MatchOptions, Title};
use std::sync::atomic::{AtomicU64, Ordering::*};

const DAWN: i32 = 104;
const JOIN_DELAY_MS: u64 = 3_000;
/// Where Halo 4's saved game has the engine's own count of steps, 60 a second (read in ten of them).
const STEPS: usize = 0x2e424;
/// Everybody has come by then.
const EVERYBODY_THERE: u32 = 300;
/// Everybody may join.
const ALL: u64 = 0;
/// The map does not run yet. Any other number is the time in milliseconds when the last two may join.
const LOADING: u64 = u64::MAX;

#[derive(Debug)]
pub struct Arrival(AtomicU64);

impl Arrival {
    pub const fn everybody() -> Self {
        Self(AtomicU64::new(ALL))
    }

    /// For the match that starts next.
    pub fn prepare(&self, options: &MatchOptions) {
        let staged = (options.title, options.mode, options.map, options.players)
            == (Title::Halo4, 1, DAWN, 4);
        self.0.store(if staged { LOADING } else { ALL }, Release);
    }

    /// The match goes on from this saved game, which has a place for each of them. Whoever came later would have left it for
    /// the engine, and begin elsewhere with other weapons. `false`: it was made before the last two had come, so it has no
    /// place for them, and the picture would stay black. That is the first seconds, so the match begins there anew.
    fn goes_on(&self, saved: &[u8]) -> bool {
        if self.0.load(Acquire) == ALL {
            return true;
        }
        let steps = saved.get(STEPS..STEPS + 4).and_then(|b| b.try_into().ok());
        let whole = steps.is_some_and(|b| u32::from_le_bytes(b) >= EVERYBODY_THERE);
        if whole {
            self.0.store(ALL, Release);
        }
        whole
    }

    /// The map runs. The engine says so more than once; only the first time counts.
    pub fn running(&self, now_ms: u64) {
        let until = now_ms.saturating_add(JOIN_DELAY_MS).min(LOADING - 1);
        let _ = self.0.compare_exchange(LOADING, until, Release, Relaxed);
    }

    /// Whether the engine may hear of this player (0 to 3) now. Once it did, it always may.
    pub fn may_join(&self, player: usize, clock_ms: impl FnOnce() -> u64) -> bool {
        if player < 2 {
            return true;
        }
        match self.0.load(Acquire) {
            ALL => true,
            LOADING => false,
            until if clock_ms() < until => false,
            until => {
                // Not a plain store: the next match may have been prepared since.
                let _ = self.0.compare_exchange(until, ALL, Release, Relaxed);
                true
            }
        }
    }
}

/// One match runs at a time.
static NOW: Arrival = Arrival::everybody();

pub(crate) fn before_start(options: &MatchOptions) {
    NOW.prepare(options);
}

pub(crate) fn goes_on(saved: &[u8]) -> bool {
    NOW.goes_on(saved)
}

/// The engine's own number for what it is doing: 1 and 9 are play.
pub fn stage(number: i32, now_ms: u64) {
    if matches!(number, 1 | 9) {
        NOW.running(now_ms);
    }
}

/// [`Arrival::may_join`] for the match that runs. The clock is the one [`stage`] gets, and is only read when it matters.
pub fn may_join(player: usize, clock_ms: impl FnOnce() -> u64) -> bool {
    NOW.may_join(player, clock_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::options;

    fn dawn() -> Arrival {
        let a = Arrival::everybody();
        a.prepare(&options(Title::Halo4, 1, DAWN, 4));
        a
    }

    #[test]
    fn the_last_two_join_three_seconds_after_the_map_runs() {
        let a = dawn();
        let at = |now| [0, 1, 2, 3].map(|player| a.may_join(player, || now));
        // However long it loads.
        assert_eq!(at(0), [true, true, false, false]);
        assert_eq!(at(1 << 40), [true, true, false, false]);
        a.running(10_000);
        assert_eq!(at(10_000), [true, true, false, false]);
        assert_eq!(at(12_999), [true, true, false, false]);
        assert_eq!(at(13_000), [true; 4]);
    }

    #[test]
    fn saying_again_that_the_map_runs_delays_nobody_and_removes_nobody() {
        let a = dawn();
        a.running(10_000);
        a.running(12_000);
        assert!(a.may_join(3, || 13_000));
        a.running(20_000);
        // Joined for good: the clock is not even read.
        assert!(a.may_join(2, || unreachable!()));
        assert!(a.may_join(3, || unreachable!()));
    }

    #[test]
    fn nobody_waits_anywhere_else() {
        for (title, mode, map, players) in [
            (Title::Halo4, 1, DAWN, 3),
            (Title::Halo4, 1, DAWN, 2),
            (Title::Halo4, 1, DAWN + 1, 4),
            (Title::Halo4, 2, DAWN, 4),
            (Title::Halo4, 3, DAWN, 4),
            (Title::Halo3, 1, DAWN, 4),
        ] {
            let a = dawn();
            a.prepare(&options(title, mode, map, players));
            assert!((0..4).all(|player| a.may_join(player, || unreachable!())));
            a.running(5);
            assert!((0..4).all(|player| a.may_join(player, || unreachable!())));
        }
    }

    #[test]
    fn nobody_waits_who_goes_on_from_a_saved_game() {
        let saved = |steps: u32| [vec![0; STEPS], steps.to_le_bytes().into()].concat();
        let a = dawn();
        // Made before they came, or nobody knows.
        assert!(!a.goes_on(&saved(4)) && !a.goes_on(&[]));
        assert!(!a.may_join(2, || unreachable!()));
        assert!(a.goes_on(&saved(900)));
        assert!((0..4).all(|player| a.may_join(player, || unreachable!())));
        a.running(5);
        assert!((0..4).all(|player| a.may_join(player, || unreachable!())));
    }

    #[test]
    fn a_match_prepared_meanwhile_keeps_its_wait() {
        let a = dawn();
        a.running(0);
        // The old match finds that the time is up just as the next one is prepared.
        let joined = a.may_join(2, || {
            a.prepare(&options(Title::Halo4, 1, DAWN, 4));
            5_000
        });
        assert!(joined);
        assert!(!a.may_join(2, || 5_000));
    }

    #[test]
    fn a_clock_at_its_end_is_still_a_time() {
        let a = dawn();
        a.running(u64::MAX);
        assert!(!a.may_join(2, || 0));
        assert!(a.may_join(2, || u64::MAX));
    }
}
