//! Four engines' frame limiters (ODST, Reach, Halo 4 and Groundhog) wait by asking `QueryPerformanceCounter` over and
//! over. They sleep for whole milliseconds first, so up to 2 ms of each picture are left for that. On Windows this wastes
//! a processor nobody needs. Here the thread kept the one turn meanwhile, and the drawing thread stood still. The
//! converter gives way in wait loops, but does not take this for one, because it calls functions.
//!
//! So the one call of that loop gives way first when the engine is outside a paced match (such as loading). During a
//! paced match [`hn_mcc::frame_time`] handles waiting off-turn for all five modern engines, and this hook skips yielding
//! while the frame clock is temporarily rolled back. The engines ask for the time in many other places, and nothing
//! changes there.
use hn_abi::{GuestFn, HostFunction, call_guest, host_fn, loud_stop, memory::image_base};
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};

/// Where the call in the loop returns to: image slot and offset. hn-image refuses any other file than the one these were
/// read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loop {
    pub slot: u32,
    pub back_at: u64,
}
/// `halo3odst.dll`: the loop from be6c6 to be74c, in the function of `hn_odst::pace`.
pub const ODST: Loop = Loop {
    slot: hn_odst::files::ENGINE_SLOT,
    back_at: 0xbe6d0,
};
/// `haloreach.dll`: the loop from 323f7 to 32472, in the function of `hn_reach::pace`.
pub const REACH: Loop = Loop {
    slot: hn_reach::files::ENGINE_SLOT,
    back_at: 0x32405,
};
/// `halo4.dll`: the loop from 5f02f to 5f097, in the function of `hn_h4::pace`.
pub const HALO4: Loop = Loop {
    slot: 0,
    back_at: 0x5f041,
};
/// `groundhog.dll`: the loop from 5ecbf to 5ed27, in the function of `hn_groundhog::pace`.
pub const GROUNDHOG: Loop = Loop {
    slot: 0,
    back_at: 0x5ecd1,
};

const NAME: &str = "QueryPerformanceCounter";
static THEIRS: OnceLock<GuestFn> = OnceLock::new();
static BACK_AT: AtomicU64 = AtomicU64::new(0);

host_fn! {
    fn QueryPerformanceCounter[ctx](count: u64) -> u32 {
        // SAFETY: a function of the game's begins with its return address on the stack.
        if !hn_mcc::frame_time::in_paced_call()
            && unsafe { ((*ctx).rsp as *const u64).read() } == BACK_AT.load(Relaxed)
        {
            hn_turn::solo_yield();
        }
        let Some(&theirs) = THEIRS.get() else {
            loud_stop("QueryPerformanceCounter before limiter::provide")
        };
        // SAFETY: the registers of this thread, which holds the turn, and the game's own argument.
        unsafe { call_guest(ctx, theirs, &[count]) as u32 }
    }
}

/// Before the engine's images are bound. Once: a program plays one match.
pub fn provide(there: &[HostFunction], of: Loop) {
    let Some(theirs) = there.iter().find(|f| f.name == NAME && f.finished) else {
        loud_stop("hn-win32 has no QueryPerformanceCounter")
    };
    THEIRS.get_or_init(|| theirs.call);
    BACK_AT.store(image_base(of.slot) + of.back_at, Relaxed);
    hn_win32::provide(&[HostFunction {
        call: QueryPerformanceCounter,
        ..*theirs
    }]);
}
