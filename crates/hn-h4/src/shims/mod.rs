//! The Windows functions Halo 4 and Groundhog import that `hn-win32` and `hn-math` do not have yet. [`install`] puts
//! them in. They are few and rarely called; each does the whole of what the engine can ask of it, or stops by name.
//!
//! **Stops by name (exit 70):** `DebugBreak`, `CallWindowProcW`, `GetGUIThreadInfo`, `WSAAsyncSelect`, `inet_ntoa`
//! here, and `__intrinsic_setjmp` and `longjmp` in `hn-win32`: those two need the converter.
//!
//! **Not bit-checked:** `atan`, `cos`, `exp`, `log10` and `tan` are Apple's, not the ports `hn-math` has for Halo 3's
//! functions, so their last digit may differ from today's app. They belong in `hn-math`.
mod crt;
mod sort;
mod system;

use hn_abi::{GuestCtx, HostFunction, Win32Host, loud_stop};

pub use crt::{CONVERT, ENVIRONMENT, MATH, STDIO, STRING, TIME, VCRUNTIME};
pub use sort::UTILITY;
pub use system::{ADVAPI32, KERNEL32, USER32, WS2_32};

/// Every function here.
pub fn all() -> impl Iterator<Item = HostFunction> {
    [
        ADVAPI32,
        CONVERT,
        ENVIRONMENT,
        KERNEL32,
        MATH,
        STDIO,
        STRING,
        TIME,
        USER32,
        UTILITY,
        VCRUNTIME,
        WS2_32,
    ]
    .into_iter()
    .flatten()
    .copied()
}

/// Before any image is loaded.
pub fn install() {
    let all: Vec<_> = all().collect();
    hn_win32::provide(&all);
}

/// A function `hn-win32` has.
fn windows(dll: &str, name: &str) -> hn_abi::GuestFn {
    match hn_win32::Windows.function(dll, name) {
        Some(function) => function.call,
        None => loud_stop(&format!("{dll}!{name} is not there")),
    }
}

/// Calls one of `hn-win32`'s functions, resolving its entry point once per call site.
///
/// Must be called inside an `unsafe` block with `ctx` belonging to this thread, the thread holding
/// the turn, and `args` matching what the target function takes.
macro_rules! forward_cached {
    ($ctx:expr, $dll:expr, $name:expr, $args:expr) => {{
        static CELL: std::sync::OnceLock<hn_abi::GuestFn> = std::sync::OnceLock::new();
        let function = *CELL.get_or_init(|| $crate::shims::windows($dll, $name));
        hn_abi::call_guest($ctx, function, $args)
    }};
}
pub(crate) use forward_cached;

/// Room on the game stack while `work` runs, for what a Windows function must be given an address of.
///
/// # Safety
/// `ctx` is this thread's and its stack has the room.
unsafe fn with_locals<R>(ctx: *mut GuestCtx, bytes: usize, work: impl FnOnce(u64) -> R) -> R {
    // SAFETY: the caller's promise.
    unsafe {
        let before = (*ctx).rsp;
        let at = (before - bytes as u64) & !15;
        (at as *mut u8).write_bytes(0, bytes);
        (*ctx).rsp = at;
        let result = work(at);
        (*ctx).rsp = before;
        result
    }
}

/// The characters of a game string before its zero.
///
/// # Safety
/// `at` is a string that ends in a zero.
unsafe fn text<T: Copy + Default + PartialEq>(at: u64) -> Vec<T> {
    let mut all = Vec::new();
    loop {
        // SAFETY: the caller's promise.
        let next = unsafe { (at as *const T).add(all.len()).read_unaligned() };
        if next == T::default() {
            return all;
        }
        all.push(next);
    }
}

/// Writes a string and its zero.
///
/// # Safety
/// Room for them at `at`.
unsafe fn put<T: Copy + Default>(at: u64, value: &[T]) {
    // SAFETY: the caller's promise.
    unsafe {
        for (n, &v) in value.iter().chain(&[T::default()]).enumerate() {
            (at as *mut T).add(n).write_unaligned(v);
        }
    }
}

#[cfg(test)]
pub(crate) mod test_game {
    use hn_abi::{GuestCtx, GuestFn, call_guest};

    /// Registers and a stack.
    pub struct Game {
        ctx: Box<GuestCtx>,
        _stack: Vec<u64>,
    }
    impl Game {
        pub fn new() -> Self {
            let mut stack = vec![0u64; 1 << 14];
            let mut ctx = Box::new(GuestCtx::new());
            ctx.rsp = (stack.as_mut_ptr() as u64 + (1 << 17) - 256) & !15;
            Self { ctx, _stack: stack }
        }
        pub fn call(&mut self, function: GuestFn, args: &[u64]) -> u64 {
            // SAFETY: our own registers and stack; the tests pass what each function takes.
            unsafe { call_guest(&raw mut *self.ctx, function, args) }
        }
    }
}
