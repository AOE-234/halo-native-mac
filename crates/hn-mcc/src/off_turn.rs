//! Two pieces of the engines that need no turn: unpacking files, and decoding Vorbis sound.
//!
//! Both only compute. Everything they can reach asks for no lock, uses no atomic instruction, calls through no address and
//! writes to no variable of the engine; `checks/off-turn.py` follows every call in the game's own files and says so. What
//! they read and write belongs to the one file or sound until they are done. The code stays the converted one, so the
//! results are the same bits (any converted inline import cache writes once via release-store). Each engine's crate says
//! where its pieces are.
//!
//! The unpacker is a fiber that goes back to the engine for more data. `SwitchToFiber` in hn-win32 takes the turn for that.
use hn_abi::{GuestCtx, HookOriginalFn};
use std::sync::OnceLock;

/// Runs something without the turn, and has it again afterwards: `hn_turn::outside`.
pub type Outside = fn(&mut dyn FnMut());
static OUTSIDE: OnceLock<Outside> = OnceLock::new();

/// From now on the pieces run without the turn. Before that, and in a program that never calls this, they keep it.
pub fn install(outside: Outside) {
    OUTSIDE.get_or_init(|| outside);
}

/// Runs the engine's own function.
///
/// # Safety
/// Called by converted code as the function itself would be, with the turn. The function is one that needs none.
pub unsafe fn run(ctx: *mut GuestCtx, original: HookOriginalFn) {
    // SAFETY: the caller's promise.
    let mut work = || unsafe { original(ctx) };
    match OUTSIDE.get() {
        Some(outside) => outside(&mut work),
        None => work(),
    }
}
