//! Halo 2 unpacks its maps without the turn. See [`off_turn`].
//!
//! The place is the inner loop of the engine's own zlib (`inflate_fast`), where nearly all of its time goes. It calls nothing,
//! uses no atomic instruction and writes to no variable of the engine: only to the stream and the buffers it was handed. The
//! function around it stays under the turn, because it asks for memory through addresses.
use hn_abi::{GuestCtx, HookOriginalFn, host_fn};
use hn_mcc::off_turn;

/// Offset of the function in `halo2.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x57_cba0;
pub const STARTS_WITH: [u8; 12] = [
    0x48, 0x89, 0x4c, 0x24, 0x08, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41,
];

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h2_unpack_rule(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { off_turn::run(ctx, original) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    static OUT: AtomicU32 = AtomicU32::new(0);
    static DONE: AtomicU32 = AtomicU32::new(0);
    fn outside(work: &mut dyn FnMut()) {
        OUT.fetch_add(1, Relaxed);
        work();
        OUT.fetch_add(1, Relaxed);
    }
    unsafe extern "C-unwind" fn unpacks(_: *mut GuestCtx) {
        assert_eq!(OUT.load(Relaxed) % 2, 1, "unpacks with the turn");
        DONE.fetch_add(1, Relaxed);
    }

    #[test]
    fn both_unpackers_give_up_the_turn_and_take_it_back() {
        off_turn::install(outside);
        for rule in [
            hn_h2_unpack_rule,
            crate::unpack_packs::hn_h2_unpack_packs_rule,
        ] {
            // SAFETY: neither rule nor the function above looks at the registers.
            unsafe { rule(std::ptr::null_mut(), unpacks) };
        }
        assert_eq!((OUT.load(Relaxed), DONE.load(Relaxed)), (4, 2));
    }
}
