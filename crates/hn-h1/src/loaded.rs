//! A Halo CE mission begins to play as soon as its map is loaded.
//!
//! When all is loaded the engine fills its loading bar, tells the host so (stage 7) and sleeps for two seconds, once
//! (`halo1.dll` 92e70, called from af4b7f). Then it tells the host that play begins. Nobody reads or unpacks meanwhile.
//! That one sleep only lets the others have the turn; every other one stays as long as it is. The engine's clock is not
//! touched: with its clock ahead it loads far longer.
use hn_abi::{GuestFn, HostFunction, call_guest, host_fn, loud_stop, memory::image_base};
use std::sync::OnceLock;

/// The image's slot, where the sleep returns to in it, and how long it is.
const SLOT: u32 = 11;
const BACK_AT: u64 = 0xaf_4b84;
const PAUSE: u32 = 2000;

const NAME: &str = "Sleep";
static THEIRS: OnceLock<GuestFn> = OnceLock::new();

/// How long to sleep for whoever comes from `back_at`, an offset in the engine.
fn wanted(ms: u32, back_at: u64) -> u32 {
    if ms == PAUSE && back_at == BACK_AT {
        0
    } else {
        ms
    }
}

host_fn! {
    fn Sleep[ctx](ms: u32) {
        // SAFETY: a function of the game's begins with its return address on the stack.
        let back = unsafe { ((*ctx).rsp as *const u64).read() };
        let ms = wanted(ms, back.wrapping_sub(image_base(SLOT)));
        let Some(&theirs) = THEIRS.get() else {
            loud_stop("Sleep before loaded::provide")
        };
        // SAFETY: the registers of this thread, which holds the turn.
        unsafe { call_guest(ctx, theirs, &[u64::from(ms)]) };
    }
}

/// Before the engine's images are bound. Once: a program plays one match.
pub fn provide(there: &[HostFunction]) {
    let Some(theirs) = there.iter().find(|f| f.name == NAME && f.finished) else {
        loud_stop("hn-win32 has no Sleep")
    };
    THEIRS.get_or_init(|| theirs.call);
    hn_win32::provide(&[HostFunction {
        call: Sleep,
        ..*theirs
    }]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pause_after_loading_is_left_out() {
        assert_eq!(wanted(2000, 0xaf_4b84), 0);
        // Another sleep as long, another one from there, and one from another image.
        assert_eq!(wanted(2000, 0x92_e70), 2000);
        assert_eq!(wanted(10, 0xaf_4b84), 10);
        assert_eq!(wanted(2000, u64::MAX - 5), 2000);
    }
}
