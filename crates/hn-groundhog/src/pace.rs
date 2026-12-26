//! Halo 2 Anniversary multiplayer's frame time, corrected: see [`frame_time`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::frame_time::{self, Places};

/// Offset of the function in `groundhog.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0x5eaf0;
pub const STARTS_WITH: [u8; 4] = [0x48, 0x8b, 0xc4, 0x53];
const PLACES: Places = Places {
    slot: 0,
    index: 0x1049118,
    match_ptr: 0x40,
    runs: 0x2cf50,
    times: 0x2a0,
    start: 0x8,
    limited: 0xec_60c8,
    wanted: 0xe5_bd9c,
};

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_groundhog_pace_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { frame_time::run(ctx, original, &PLACES) }
    }
}
