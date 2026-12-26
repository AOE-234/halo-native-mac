//! The engine's own count of game steps, read from its data for the current thread, as `hn-h3` does it for Halo 3. The
//! places are those of the function at 0x9eefc of groundhog.dll, which gives the time in seconds: the same code as Halo 3's
//! at 0xf3378, apart from the first number.

/// Place of the address of the game's clock in the engine's data for a thread.
const GAME_CLOCK: usize = 0x90;
/// Place of the number of finished steps in that clock.
const STEPS: usize = 0xc;

/// How many steps the match has finished. `None` on a thread that has no game clock, and before there is one.
///
/// # Safety
/// `block` is the engine's data for this thread, and the thread holds the turn.
pub unsafe fn finished_steps(block: *const u8) -> Option<u32> {
    // SAFETY: the caller's promise; the clock lives as long as the engine shows its address here.
    unsafe {
        let clock = block.add(GAME_CLOCK).cast::<*const u8>().read();
        (!clock.is_null()).then(|| clock.add(STEPS).cast::<u32>().read_unaligned())
    }
}
