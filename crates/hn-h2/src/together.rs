//! A Halo 2 mission with two players or more shows its first picture as soon as it is there, as with one player.
//!
//! When a mission for several players has loaded, the engine hides the picture until its co-op layer runs, for 6000 ms at
//! most. That is for other machines that come in over the network. In the Anniversary graphics, with which every match
//! begins, that layer never runs any earlier: as long as the picture is hidden the engine leaves out its steps of play, and
//! the layer is woken by the first of them. So it always waits for the whole time, computes 120 pictures in each second, and
//! shows none. Nothing is loaded meanwhile, and no step of play is made.
//!
//! The rule lets the engine begin to hide the picture as always, and only sets the limit to 0. So its own end of the wait
//! (halo2+2e495c) comes with the next picture, and goes the way that it goes after six seconds. The other user of the same
//! limit, 350 ms after View has changed the graphics (halo2+52347), stays as it is.
use hn_abi::{GuestCtx, HookOriginalFn, host_fn, memory::image_base};

/// Offset of the function in `halo2.dll` that ends the loading of a map, and the bytes it starts with.
pub const PLACE: u32 = 0x5_20f0;
pub const STARTS_WITH: [u8; 10] = [0x40, 0x57, 0x48, 0x83, 0xec, 0x20, 0x80, 0x3d, 0xc3, 0xe8];
/// The engine's image slot, and where it keeps the address of what draws the Anniversary picture.
const SLOT: u32 = 10;
const PICTURE: u64 = 0x1e9_1218;
/// In that object: for how many milliseconds the picture is hidden, and whether it is.
const LIMIT: usize = 0x84;
const HIDDEN: usize = 0x88;
const SIX_SECONDS: u32 = 6000;

/// The limit to be kept.
fn limit(theirs: u32, hidden: bool) -> u32 {
    match hidden && theirs == SIX_SECONDS {
        true => 0,
        false => theirs,
    }
}

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h2_together_rule(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be, on the same thread, which holds the turn. The
        // function has just written the same places of the same object, if there is one.
        unsafe {
            original(ctx);
            let picture = ((image_base(SLOT) + PICTURE) as *const *mut u8).read();
            if !picture.is_null() {
                let place = picture.add(LIMIT).cast::<u32>();
                place.write(limit(place.read(), picture.add(HIDDEN).read() != 0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's look at the clock before each picture (2e4956): is the picture still hidden?
    fn hides(now: u32, begun: u32, limit: u32) -> bool {
        now.wrapping_sub(begun) < limit
    }

    #[test]
    fn the_first_picture_of_a_mission_together_is_not_hidden() {
        for begun in [0, 1, 70_000, u32::MAX] {
            assert!(hides(begun.wrapping_add(5999), begun, SIX_SECONDS));
            assert!(!hides(begun, begun, limit(SIX_SECONDS, true)), "{begun}");
        }
    }

    #[test]
    fn every_other_wait_stays() {
        assert_eq!(limit(350, true), 350); // after View
        assert_eq!(limit(SIX_SECONDS, false), SIX_SECONDS); // over already
        assert_eq!(limit(0, false), 0);
    }
}
