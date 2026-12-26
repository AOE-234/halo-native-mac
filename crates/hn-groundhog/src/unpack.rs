//! Groundhog unpacks its files without the turn. See [`off_turn`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::off_turn;

/// Offset of the function in `groundhog.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x80_766c;
pub const STARTS_WITH: [u8; 8] = [0x40, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41];

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_groundhog_unpack_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { off_turn::run(ctx, original) }
    }
}
