//! Groundhog decodes its sounds without the turn. See [`off_turn`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::off_turn;

/// Offset of the function in `groundhog.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0xa3_c880;
pub const STARTS_WITH: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c];

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_groundhog_vorbis_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { off_turn::run(ctx, original) }
    }
}
