//! Halo 2 says that its map is ready as soon as it is.
//!
//! Every machine tells the session what it is and how far its map is loaded, and a match only starts when all of them have
//! said "ready". To save the network the engine tells it once in 2000 ms at most (halo2+860e64). The first time is when the
//! session is made; about half a second later the map is ready, and that word then waits for the rest of the two seconds,
//! while nothing is read or computed. Here the only machine is this one, and telling costs one call.
//!
//! The rule changes nothing in what is told or how. Only when the state of the engine's own map is another one than the
//! session was last told, it sets the time of the last telling to 0, which is the engine's own word for "never" (halo2+8610ee
//! writes it, 860e60 reads it). Then the engine tells it at this look. Everything else that changes keeps its two seconds.
use hn_abi::{GuestCtx, HookOriginalFn, host_fn, memory::image_base};

/// Offset of the function in `halo2.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x86_0e20;
pub const STARTS_WITH: [u8; 10] = [0x48, 0x89, 0x54, 0x24, 0x10, 0x55, 0x41, 0x54, 0x41, 0x57];
/// The engine's image slot, where it keeps the state of its own map, and when each session was last told.
const SLOT: u32 = 10;
const STATE: u64 = 0x188_2ecc;
const TOLD_AT: u64 = 0x188_31c0;
/// In the session: its number. In what the function gets second: the state that the session was told.
const NUMBER: usize = 0x28;
const TOLD: usize = 0x6c;

/// When the session was last told, for the engine to reckon with.
fn told_at(theirs: u32, state: u32, told: u32) -> u32 {
    if state == told { theirs } else { 0 }
}

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h2_ready_rule(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be, on the same thread, which holds the turn. The
        // function reads the same places itself, and its session is number 0 or 1 of two.
        unsafe {
            let number = ((*ctx).rcx as *const u8).add(NUMBER).cast::<i32>().read();
            let told = ((*ctx).rdx as *const u8).add(TOLD).cast::<u32>().read_unaligned();
            let state = ((image_base(SLOT) + STATE) as *const u32).read();
            let place = ((image_base(SLOT) + TOLD_AT) as *mut u32).offset(number as isize);
            place.write(told_at(place.read(), state, told));
            original(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's look at the clock (860e60): may the session be told now?
    fn may_tell(now: u32, last: u32) -> bool {
        last == 0 || now.wrapping_sub(last) as i32 >= 2000
    }

    #[test]
    fn a_map_that_is_ready_is_told_at_once() {
        let (first, ready) = (5000, 5480);
        assert!(!may_tell(ready, first)); // the engine alone
        assert!(may_tell(ready, told_at(first, 3, 0)));
    }

    #[test]
    fn what_was_told_already_keeps_its_time() {
        assert_eq!(told_at(5000, 3, 3), 5000);
        assert_eq!(told_at(5000, 0, 0), 5000);
        assert_eq!(told_at(0, 3, 3), 0);
    }
}
