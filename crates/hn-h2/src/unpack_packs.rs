//! Halo 2 unpacks the packs of the Anniversary graphics without the turn. See [`off_turn`].
//!
//! The place is the inner loop of a second zlib in the engine. What `unpack.rs` says about the first holds here as well.
use hn_abi::{GuestCtx, HookOriginalFn, host_fn};
use hn_mcc::off_turn;

/// Offset of the function in `halo2.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x4ef0;
pub const STARTS_WITH: [u8; 12] = [
    0x48, 0x89, 0x4c, 0x24, 0x08, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41,
];

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h2_unpack_packs_rule(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { off_turn::run(ctx, original) }
    }
}
