//! Halo 4 begins as soon as its map is loaded: see [`hn_mcc::loaded`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::loaded::{self, Places};

/// Offset of the function in `halo4.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x34_03b0;
pub const STARTS_WITH: [u8; 8] = [0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0x33, 0xdb];
const PLACES: Places = Places {
    slot: 0,
    told: 0x10b_ee04,
};

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_h4_loaded_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { loaded::run(ctx, original, &PLACES) }
    }
}
