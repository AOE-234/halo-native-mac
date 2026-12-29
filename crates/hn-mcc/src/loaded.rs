//! Halo 3, ODST, Reach, Halo 4 and Groundhog begin to play as soon as everything is loaded. Each engine's crate says in
//! its `loaded.rs` where its fields live.
//!
//! One small function of the engine answers "may the match begin?". Once the loading bar stands at 0.9 it tells the host
//! that all is loaded (stage 7) and notes the time. From then on the engine waits for 2.0 seconds, in two places at once:
//! that function answers no, so the match stands still; and the drawing thread asks the same time and shows the loading
//! page, or black, in place of the match. Reach, Halo 4 and Groundhog ask it in a third place.
//!
//! [`run`] sets the noted time back, once, by a little more than the engine waits for. So every place finds the wait over
//! at the same moment, as after the real two seconds. To answer yes for the one function is not enough: the match then
//! runs for two seconds that nobody sees. Nothing but this wait reads the time, and the number 2.0, which others read,
//! stays as it is.
use hn_abi::{GuestCtx, HookOriginalFn, memory::image_base};

/// Where one engine keeps what this needs.
pub struct Places {
    /// The engine's image slot.
    pub slot: u32,
    /// Offset of the time at which stage 7 was told, in milliseconds. [`NOT_YET`] before that.
    pub told: u64,
}

const NOT_YET: u32 = u32::MAX;
/// In milliseconds.
const LONG_AGO: u32 = 2001;

/// The time to be noted, if the engine has noted `after` in this call where `before` stood.
fn noted(before: u32, after: u32) -> Option<u32> {
    let now = before == NOT_YET && after != NOT_YET;
    // The engine's clock starts at 0, and "not yet" is a number too.
    now.then(|| match after.wrapping_sub(LONG_AGO) {
        NOT_YET => NOT_YET - 1,
        long_ago => long_ago,
    })
}

/// Runs the engine's function, and lets the two seconds be over as soon as they begin.
///
/// # Safety
/// Called by converted code as the function itself would be, with the engine at `places`.
pub unsafe fn run(ctx: *mut GuestCtx, original: HookOriginalFn, places: &Places) {
    // SAFETY: the engine's own function reads and writes the same place, on this thread, which holds the turn.
    unsafe {
        let told = (image_base(places.slot) + places.told) as *mut u32;
        let before = told.read();
        original(ctx);
        if let Some(time) = noted(before, told.read()) {
            told.write(time);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two tests of the engine: `halo3.dll` 274330, for the match, and 2743a8, for the drawing thread.
    fn begins(now: u32, told: u32) -> bool {
        told != NOT_YET && now.wrapping_sub(told) as f32 / 1000.0 > 2.0
    }
    fn hides(now: u32, told: u32) -> bool {
        told != NOT_YET && now.wrapping_sub(told) as i32 as f32 / 1000.0 <= 2.0
    }

    #[test]
    fn the_match_begins_and_is_seen_at_once() {
        for now in [0, 1, 1999, 2000, 2001, 70_000, u32::MAX - 1] {
            // As the engine leaves it: two seconds of standing still behind the loading page.
            assert!(!begins(now, now) && hides(now, now));
            let told = noted(NOT_YET, now).unwrap();
            assert!(begins(now, told), "{now}");
            assert!(!hides(now, told), "{now}");
        }
    }

    #[test]
    fn the_time_is_set_back_only_once() {
        assert_eq!(noted(NOT_YET, NOT_YET), None); // still loading
        assert_eq!(noted(68_000, 68_000), None);
        assert_eq!(noted(68_000, NOT_YET), None); // the next map
    }
}
