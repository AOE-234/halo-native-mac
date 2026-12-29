//! Halo 2 versus begins to load as soon as everybody is ready.
//!
//! The engine has a lobby of its own, from the time when it was shown and people came in over the network. Once a player is
//! there it counts down from 2, one number after each 1000 ms. Here the players have chosen everything before the engine
//! starts, and nobody sees that lobby.
//!
//! The rule lets the engine count as always, each number once and in its order, and with everything that it does at each
//! one. Only the time from which it counts is set back, so the next look finds the second over. Nothing else reads it. At 0
//! the engine asks whether every machine has the map ready, and starts at 1 again as long as one has not.
use hn_abi::{GuestCtx, HookOriginalFn, host_fn};

/// Offset of the function in `halo2.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x89_3580;
pub const STARTS_WITH: [u8; 10] = [0x48, 0x89, 0x5c, 0x24, 0x18, 0x48, 0x89, 0x6c, 0x24, 0x20];
/// In the object that the function gets: since when the number stands, in milliseconds, and the number. Below 0 while
/// nothing counts.
const SINCE: usize = 0x20;
const LEFT: usize = 0x24;
const SECOND: u32 = 1000;

/// Since when the number counts as standing.
fn since(theirs: u32, left: i32) -> u32 {
    if left > 0 {
        theirs.wrapping_sub(SECOND)
    } else {
        theirs
    }
}

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h2_countdown_rule(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be. That function reads and writes the same places
        // of its object, and the object outlives the call.
        unsafe {
            let lobby = (*ctx).rcx as *mut u8;
            original(ctx);
            let left = lobby.add(LEFT).cast::<i32>().read();
            let place = lobby.add(SINCE).cast::<u32>();
            place.write(since(place.read(), left));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's own count (893580) at a time that stands still. Gives what it has said.
    fn count(from: i32, ours: bool) -> Vec<i32> {
        let (now, mut begun, mut left, mut number, mut said) = (5u32, 0u32, -1, from, vec![]);
        for _look in 0..5 {
            if number != left {
                (begun, left) = (now, number);
            }
            if number > 0 && now.wrapping_sub(begun) >= SECOND {
                number -= 1;
                (begun, left) = (now, number);
                said.push(number);
            }
            if ours {
                begun = since(begun, left);
            }
        }
        said
    }

    #[test]
    fn every_number_is_said_once_and_no_second_passes() {
        assert_eq!(count(1, true), [0]);
        assert_eq!(count(2, true), [1, 0]);
        // The same without us: nothing happens while the clock stands.
        assert!(count(2, false).is_empty());
    }

    #[test]
    fn nothing_changes_while_nothing_counts() {
        assert_eq!(since(7, 0), 7);
        assert_eq!(since(7, -1), 7);
    }
}
