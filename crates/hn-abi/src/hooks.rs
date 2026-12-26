//! The places where the referee may listen in an engine (plan 3).
//!
//! A converted program may not change its own code, so hooks are fixed when it is linked. At place N of
//! the engine's list the converter emits a call to `hn_hook_N(ctx, original)`. The lists are the referee's, one file per
//! engine in `referee/hooks/`; this crate knows no engine's addresses. Two libraries define those functions, and which
//! one is linked is the only difference between two programs:
//!
//! * `hn-hooks-default`, in the app the user gets: calls `original` and does nothing else.
//! * `referee/hooks`: records, and replaces the clock and the seed.
//!
//! Both are linked as finished machine code, outside ThinLTO, so converted functions are the same in both programs.
//!
//! **A hook is a [`GuestFn`] with one more argument.** It either calls `original(ctx)`, which stores the result and
//! returns for it, or it does not and ends with [`finish`](crate::finish).
//!
//! **A hook library shares only C functions with the program**, never Rust variables: built apart, it has its own copy of
//! this crate. It uses `hn-abi` with `default-features = false`.
use crate::{GuestCtx, GuestFn, host::with_arguments, memory::LiveAllocation};
use std::ffi::c_void;

/// What would have run at a hooked place: the converted function, or the host function behind an import.
pub type HookOriginalFn = GuestFn;
pub type HookFn = unsafe extern "C-unwind" fn(ctx: *mut GuestCtx, original: HookOriginalFn);

// Defined by the hook library that is linked.
unsafe extern "C-unwind" {
    pub fn hn_hook_0(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_1(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_2(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_3(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_4(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_5(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_6(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_7(ctx: *mut GuestCtx, original: HookOriginalFn);
    pub fn hn_hook_8(ctx: *mut GuestCtx, original: HookOriginalFn);

    /// The engine's own data for the current thread, by the loader's index.
    pub fn hn_thread_block(index: u32) -> *mut u8;
}

// What the program offers a hook library.
unsafe extern "C-unwind" {
    /// Calls game code at an address and comes back, as the Intel instruction `call target` does.
    ///
    /// **It pushes the return address itself; the caller must not.** With `S` for `rsp` at the call:
    /// * The caller sets `rsp = S` on a 16-byte line, with 32 free bytes at `[S]` for the first four arguments and any
    ///   further ones at `[S+0x20]` and up.
    /// * The target starts with `rsp = S-8` and [`HOST_RETURN`](crate::memory::HOST_RETURN) at `[S-8]`, as every
    ///   [`GuestFn`] does, and takes that address off again.
    /// * The caller gets `rsp = S` back: net change 0.
    ///
    /// An unknown target stops loudly, and so does one that comes back with another `rsp`. [`call_guest_at`] sets up the
    /// arguments too and is the easier way.
    ///
    /// Not for converted code: its own calls have pushed their real return address already, and go through the
    /// converter's dispatcher.
    ///
    /// Defined by hn-image (P1.4) as a look-up followed by [`enter_guest`](crate::enter_guest), so until then a library
    /// that uses it does not link.
    pub fn hn_call_guest(ctx: *mut GuestCtx, target: u64);
    /// Calls `see(context, allocation)` for every live allocation, by rising address:
    /// [`Win32Host::live_allocations`](crate::Win32Host::live_allocations) for a library that cannot reach the program's
    /// Rust. The caller holds the turn, and `see` neither allocates game memory nor keeps the pointer. Defined by hn-win32
    /// (P1.4).
    pub fn hn_live_allocations(see: SeeAllocationFn, context: *mut c_void);
}
pub type SeeAllocationFn =
    unsafe extern "C-unwind" fn(context: *mut c_void, allocation: *const LiveAllocation);
unsafe extern "C" {
    /// [`thread_environment`](crate::thread_environment) of the program.
    pub fn hn_thread_environment() -> *mut u8;
}

/// All nine, in order. A constant, so that only a program that uses it needs a hook library.
pub const HOOKS: [HookFn; 9] = [
    hn_hook_0, hn_hook_1, hn_hook_2, hn_hook_3, hn_hook_4, hn_hook_5, hn_hook_6, hn_hook_7,
    hn_hook_8,
];

/// [`call_guest`](crate::call_guest) for a hook that knows an address and not a function: sets up the arguments and the
/// stack, goes through [`hn_call_guest`] and puts `rsp` back.
///
/// # Safety
/// As for [`call_guest`](crate::call_guest), with `target` in place of the function.
#[inline] // so that only a program that uses it needs `hn_call_guest`
pub unsafe fn call_guest_at(ctx: *mut GuestCtx, target: u64, args: &[u64]) -> u64 {
    // SAFETY: the caller's promises; `with_arguments` leaves the stack as `hn_call_guest` wants it.
    unsafe { with_arguments(ctx, args, |ctx| hn_call_guest(ctx, target)) }
}
