//! The engine's own count of game steps, read from its data for the current thread. In the same places as the referee's
//! recorder reads them (`referee/hooks/src/lib.rs`).

/// Place of the address of the game's clock in the engine's data for a thread.
const GAME_CLOCK: usize = 0xc8;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_without_a_clock_has_no_steps() {
        let mut block = [0u64; 32];
        // SAFETY: laid out as the engine does, as far as it is read.
        unsafe {
            assert_eq!(finished_steps(block.as_ptr().cast()), None);
            let clock = [0u32, 0, 0, 77];
            block[GAME_CLOCK / 8] = clock.as_ptr() as u64;
            assert_eq!(finished_steps(block.as_ptr().cast()), Some(77));
        }
    }
}
