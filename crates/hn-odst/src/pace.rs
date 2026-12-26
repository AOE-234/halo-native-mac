//! Halo 3: ODST's frame time, corrected: see [`frame_time`].
use hn_abi::{HookOriginalFn, host_fn};
use hn_mcc::frame_time::{self, Places};

/// Offset of the function in `halo3odst.dll`, and the bytes it starts with.
pub const PLACE: u32 = 0xbe520;
pub const STARTS_WITH: [u8; 4] = [0x40, 0x55, 0x53, 0x56];
const PLACES: Places = Places {
    slot: 6,
    index: 0xa8fb1c,
    match_ptr: 0x40,
    runs: 0xfaf4,
    times: 0x220,
    start: 0x10,
    limited: 0x8e_0d4c,
    wanted: 0x8e_0d50,
};

host_fn! {
    /// Runs in place of the function at [`PLACE`].
    native pub fn hn_odst_pace_rule(ctx: *mut hn_abi::GuestCtx, original: HookOriginalFn) {
        // SAFETY: called by converted code as the function itself would be.
        unsafe { frame_time::run(ctx, original, &PLACES) }
    }
}
