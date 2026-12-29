//! The hooks of the app the player gets: each runs what would have run without it. The referee's own library defines the same
//! functions and is linked instead of this one for recordings (see `hn_abi::hooks` and `crates/hn-app/build.rs`).
//!
//! It is linked as finished machine code: the workspace builds Rust without LTO, so nothing here can be mixed into a
//! converted function.
#![warn(clippy::undocumented_unsafe_blocks)]
use hn_abi::{
    GuestCtx, HookOriginalFn, hooks::hn_thread_environment, host_fn, loud_stop, thread_block,
};

macro_rules! run_the_original {
    ($($name:ident)*) => {$(
        host_fn! {
            native pub fn $name(ctx: *mut GuestCtx, original: HookOriginalFn) {
                // SAFETY: the converter passes the current registers and the function that belongs here.
                unsafe { original(ctx) }
            }
        }
    )*};
}
run_the_original!(hn_hook_0 hn_hook_1 hn_hook_2 hn_hook_3 hn_hook_4 hn_hook_5 hn_hook_6 hn_hook_7 hn_hook_8);

host_fn! {
    /// The engine's own data for the current thread.
    native pub fn hn_thread_block(index: u32) -> *mut u8 {
        // SAFETY: only reads a variable of this thread.
        let environment = unsafe { hn_thread_environment() };
        if environment.is_null() {
            loud_stop("hn_thread_block: this thread was never given a thread environment")
        }
        // SAFETY: `set_thread_environment` was given a valid block.
        unsafe { thread_block(environment, index) }
    }
}
