//! Halo: Reach's frame time, corrected: see [`frame_time`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::frame_time::{self, Places};

/// Offset of the function in `haloreach.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x3224c;
pub const STARTS_WITH: [u8; 4] = [0x48, 0x8b, 0xc4, 0x48];
const PLACES: Places = Places {
    slot: 7,
    index: 0xc17b18,
    match_ptr: 0x48,
    runs: 0x1eab0,
    times: 0x298,
    start: 0x10,
    limited: 0xaf_c094,
    wanted: 0xaf_c090,
};

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_reach_pace_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { frame_time::run(ctx, original, &PLACES) }
    }
}
