//! For this crate's own trials only (feature `trial`): forced pauses, a planted fault, and a look inside.
use crate::os;
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::*},
};

/// After every so many hand-overs the leaving thread stops this many microseconds, right after its exchange.
pub static PAUSE_EVERY: AtomicU32 = AtomicU32::new(0);
pub static PAUSE_MICROSECONDS: AtomicU32 = AtomicU32::new(0);
pub static PAUSES: AtomicU32 = AtomicU32::new(0);
/// The planted fault: look at the other thread's record once more after the hand-over, as Step 0's `solo_leave` did.
pub static LOOK_AFTER_HAND_OVER: AtomicBool = AtomicBool::new(false);
/// Game stacks wherever macOS likes. The sanitizers cannot follow memory at the game's own addresses.
pub static STACKS_ANYWHERE: AtomicBool = AtomicBool::new(false);

static HAND_OVERS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn after_exchange(was: u32, address: *mut u32, asleep: u32) -> u32 {
    let every = PAUSE_EVERY.load(Relaxed);
    if every != 0 && HAND_OVERS.fetch_add(1, Relaxed).is_multiple_of(every) {
        PAUSES.fetch_add(1, Relaxed);
        // SAFETY: no conditions.
        unsafe { libc::usleep(PAUSE_MICROSECONDS.load(Relaxed)) };
    }
    if LOOK_AFTER_HAND_OVER.load(Relaxed) {
        // SAFETY: none, on purpose. This is the fault AddressSanitizer has to find.
        let again = unsafe { AtomicU32::from_ptr(address) }.load(SeqCst);
        return if again == asleep { asleep } else { was };
    }
    was
}

/// Threads that came for a turn, and how many of them had the one right macOS class.
pub static THREADS: AtomicU32 = AtomicU32::new(0);
pub static RIGHT_CLASS: AtomicU32 = AtomicU32::new(0);
pub(crate) fn saw_class() {
    THREADS.fetch_add(1, Relaxed);
    RIGHT_CLASS.fetch_add(u32::from(os::has_turn_class()), Relaxed);
}

thread_local! {
    static INSIDE: Cell<Option<fn()>> = const { Cell::new(None) };
}
/// Calls `f` whenever this thread hands over, before anything changes: to look at the stack from in there.
pub fn when_inside(f: Option<fn()>) {
    INSIDE.set(f);
}
pub(crate) fn inside() {
    if let Some(f) = INSIDE.get() {
        f();
    }
}
pub const FIRST_FUNCTION_OF_A_THREAD: *const () = crate::thread::hn_turn_thread_main as *const ();
