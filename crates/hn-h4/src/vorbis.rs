//! Halo 4 decodes its sounds without the turn. See [`off_turn`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::off_turn;

/// Offset of the function in `halo4.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0xa3_b6b0;
pub const STARTS_WITH: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c];

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h4_vorbis_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { off_turn::run(ctx, original) }
    }
}
