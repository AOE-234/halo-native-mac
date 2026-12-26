//! Dawn can run out of room for the fourth player before the first cutscene.
//! Its normal local join path works once the map is running. Keep the lobby,
//! controller routing and profile numbers intact throughout the handoff.
//! See kirklandsig/AlphaRing, CGameManagerSplitscreen.cpp (MIT).
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

const LOADING: u64 = u64::MAX;
const JOIN_DELAY_MS: u64 = 3_000;
const ALL: u64 = 0;

pub struct Arrival(AtomicU64);
impl Arrival {
    pub fn new(title: &str, mode: i32, map: i32, seats: usize) -> Self {
        let staged = (title, mode, map, seats) == ("halo4", 1, 104, 4);
        Self(AtomicU64::new(if staged { LOADING } else { ALL }))
    }

    /// Repeated game state reports must never delay joining or remove a player.
    pub fn running(&self, now: u64) {
        let _ = self
            .0
            .compare_exchange(LOADING, now + JOIN_DELAY_MS, Release, Relaxed);
    }

    /// Only the local player list is staggered. Gamepad input stays live.
    pub fn present(&self, seat: usize, clock: impl FnOnce() -> u64) -> bool {
        if seat < 2 {
            return true;
        }
        match self.0.load(Acquire) {
            ALL => true,
            LOADING => false,
            until if clock() < until => false,
            _ => {
                self.0.store(ALL, Release);
                true
            }
        }
    }
}
