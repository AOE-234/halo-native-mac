//! Halo 3's frame time, paced off-turn: see [`hn_mcc::frame_time`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::frame_time::{self, Places};

/// Offset of the function in `halo3.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0xb0edc;
pub const STARTS_WITH: [u8; 4] = [0x40, 0x55, 0x53, 0x56];
const PLACES: Places = Places {
    slot: 0,
    index: 0xa39f9c,
    match_ptr: 0x48,
    runs: 0xfb70,
    times: 0x200,
    start: 0x10,
    limited: 0x89_cc5c,
    wanted: 0x89_cc60,
};

host_fn! {
    /// Runs in place of the function at [`PLACE`]. The function itself still does everything but the waiting.
    native pub fn hn_h3_frame_time(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { frame_time::run(ctx, original, &PLACES) }
    }
}
