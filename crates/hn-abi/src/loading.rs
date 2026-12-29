//! Does a match load just now? Whoever reports the engine's stages says so (`hn-mcc`), and `hn-turn` asks.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static LOADS: AtomicBool = AtomicBool::new(false);

/// From the start of an engine, or of its next map, until play begins.
pub fn set(loads: bool) {
    LOADS.store(loads, Relaxed);
}
#[inline]
pub fn now() -> bool {
    LOADS.load(Relaxed)
}
