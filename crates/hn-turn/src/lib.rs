//! Turns, threads and fibers for converted game code: at most one thread runs it at any moment (docs/plan.md 1.2).
//!
//! * [`Turns`] is hn-abi's [`TurnScheduler`]. All of them share one queue, because there is only one turn.
//! * Converted code uses the C names: it looks at `solo_wanted` in every loop and at every function entry and then calls
//!   `solo_give_way`; a wait loop looks at `solo_waiting` and calls `solo_wait_again`.
//! * A thread that hn-turn did not start calls [`adopt_thread`] before its first turn.
//!
//! How turns pass is explained in `turn.rs`.
mod fiber;
mod os;
mod thread;
#[cfg(feature = "trial")]
pub mod trial;
mod tsan;
mod turn;

pub use os::Event;
pub use turn::{AGED, TURN, outside, solo_waiting, solo_wanted};

use hn_abi::{
    HostResult, ImageLoader, TurnScheduler, loud_stop,
    services::{FiberId, ThreadId, ThreadStart},
};
use std::{sync::OnceLock, time::Duration};

std::arch::global_asm!(include_str!("arm64.s"));

/// Turns, threads and fibers of the program.
#[derive(Default)]
pub struct Turns {
    images: OnceLock<&'static dyn ImageLoader>,
}

impl Turns {
    pub const fn new() -> Self {
        Self {
            images: OnceLock::new(),
        }
    }
    /// From now on every new thread gets a Windows thread environment block from this loader. Only once.
    pub fn use_images(&self, images: &'static dyn ImageLoader) {
        if self.images.set(images).is_err() {
            loud_stop("hn-turn: a second image loader");
        }
    }
    /// `ExitThread`: ends the current game thread at once. As in Windows, no open function is finished.
    pub fn exit_thread(&self, code: u32) -> ! {
        thread::exit(code)
    }
    /// Forgets a thread that has ended, when the game closes its last handle. False if it has not.
    pub fn forget(&self, thread: ThreadId) -> bool {
        thread::forget(thread.0)
    }
    /// [`forget`](Self::forget) as soon as the thread has ended, which may be now. Nobody may ask about it any more.
    pub fn forget_when_over(&self, thread: ThreadId) {
        thread::forget_when_over(thread.0);
    }
    /// Runs `work`, which needs the turn, for code that may be in [`outside`]: takes the turn for it then, and goes out again.
    pub fn inside<R>(&self, work: impl FnOnce() -> R) -> R {
        if !turn::is_outside() {
            return work();
        }
        struct Out;
        impl Drop for Out {
            fn drop(&mut self) {
                turn::go_outside();
            }
        }
        turn::come_back();
        let _out = Out;
        work()
    }
    /// The address the game knows a fiber by (`CreateFiber`'s answer, `GetCurrentFiber`). Its first word is the argument.
    pub fn fiber_address(&self, fiber: FiberId) -> Option<u64> {
        fiber::address_of(fiber.0)
    }
    pub fn fiber_at(&self, address: u64) -> Option<FiberId> {
        fiber::at_address(address).map(FiberId)
    }
    pub fn current_fiber(&self) -> Option<FiberId> {
        thread::current_fiber().map(FiberId)
    }
}

/// Makes the current thread one that takes turns: the macOS class all of them share, Intel's rules for NaNs, and a signal
/// stack. Nothing happens to a thread that is one already. One with macOS' class for sound keeps that.
pub fn adopt_thread() {
    if turn::is_known() {
        return;
    }
    if !os::is_real_time() && !os::take_turn_class() {
        loud_stop("hn-turn: macOS refused the class USER_INTERACTIVE");
    }
    turn::me();
}

/// True when the current thread has a signal stack, so that the fault net also works when its own stack is full.
pub fn has_signal_stack() -> bool {
    os::SignalStack::installed()
}

impl TurnScheduler for Turns {
    fn enter(&self) {
        turn::enter_after(TURN);
    }
    fn leave(&self) {
        turn::leave();
    }
    #[inline]
    fn holds_turn(&self) -> bool {
        turn::holds_turn()
    }
    fn give_way(&self) {
        turn::yield_now();
    }
    fn spawn(&self, start: ThreadStart) -> HostResult<ThreadId> {
        thread::spawn(start, self.images.get().copied()).map(ThreadId)
    }
    fn resume(&self, thread: ThreadId) -> HostResult<()> {
        thread::resume(thread.0, self.images.get().copied())
    }
    fn join(&self, thread: ThreadId, limit: Option<Duration>) -> Option<u32> {
        if turn::holds_turn() {
            hn_abi::services::blocking(self, || thread::join(thread.0, limit))
        } else {
            thread::join(thread.0, limit)
        }
    }
    fn current_thread(&self) -> ThreadId {
        ThreadId(turn::me().id)
    }
    fn set_priority(&self, thread: ThreadId, priority: i32) {
        thread::set_priority(thread.0, priority);
    }
    fn priority(&self, thread: ThreadId) -> i32 {
        thread::priority(thread.0)
    }
    fn convert_thread_to_fiber(&self, argument: u64) -> HostResult<FiberId> {
        fiber::convert_thread(argument).map(FiberId)
    }
    fn convert_fiber_to_thread(&self) -> HostResult<()> {
        fiber::convert_back()
    }
    fn create_fiber(&self, start: ThreadStart) -> HostResult<FiberId> {
        fiber::create(start).map(FiberId)
    }
    fn switch_to_fiber(&self, fiber: FiberId) {
        fiber::switch(fiber.0);
    }
    fn delete_fiber(&self, fiber: FiberId) {
        fiber::delete(fiber.0);
    }
}

// --- the C names. Today's converter writes only `solo_wanted`, `solo_waiting`, `solo_give_way` and
// `solo_wait_again` (`convert/include/converted.h`); `solo_enter`, `solo_enter_after` and `solo_leave` are what
// Step 0's converter wrote, as its programs in `tools/step0-tso-6b` still do ---

#[unsafe(no_mangle)]
extern "C" fn solo_enter() {
    turn::enter_after(TURN);
}
#[unsafe(no_mangle)]
extern "C" fn solo_enter_after(patience: u64) {
    turn::enter_after(patience);
}
#[unsafe(no_mangle)]
extern "C" fn solo_leave() {
    turn::leave();
}
/// The turn has lasted long enough. Converted code calls it through `solo_give_way`, which keeps every register.
#[unsafe(no_mangle)]
pub extern "C-unwind" fn solo_swap() {
    turn::swap();
}
/// For wait loops, `SwitchToThread` and `Sleep(0)`. Converted code calls it through `solo_wait_again`.
#[unsafe(no_mangle)]
pub extern "C-unwind" fn solo_yield() {
    turn::yield_now();
}
unsafe extern "C-unwind" {
    /// `solo_swap` and `solo_yield` for the middle of converted code: only x16, x17 and x30 change.
    pub fn solo_give_way();
    pub fn solo_wait_again();
}
