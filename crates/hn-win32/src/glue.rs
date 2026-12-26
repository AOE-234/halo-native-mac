//! What the borrowed C needs from us (`c/host.h`, `c/k32_obj.c`), and what we use of it.
use crate::{asked_by, memory, setup};
use hn_abi::{
    GuestCtx, TurnScheduler, finish,
    hooks::call_guest_at,
    host_fn, loud_stop,
    services::{ThreadId, ThreadStart},
    stop,
};
use std::{
    ffi::{CStr, c_char, c_int},
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

/// `k32_thread`, which only the C looks into.
#[repr(C)]
pub struct Thread {
    _private: [u8; 0],
}

unsafe extern "C-unwind" {
    pub fn hn_w32_caller() -> *mut GuestCtx;
    pub fn hn_w32_set_caller(ctx: *mut GuestCtx);
    pub fn hn_w32_set_errno(error: c_int);
    pub fn hn_w32_memory_status(total: *mut u64, available: *mut u64);
    pub fn k32_file_init(name: *const c_char, game: *const c_char, user: *const c_char);
    pub fn k32_file_allow(root: *const c_char);
    pub fn k32_init(command_line: *const c_char);
    fn k32_thread_run(ctx: *mut GuestCtx, thread: *mut Thread) -> u32;
    /// `ExitThread`.
    pub fn k32_exit_thread(code: u32) -> !;
    /// 256 pairs of 64-bit words: the thread's fiber-local storage.
    pub fn k32_fls() -> *mut [u64; 512];
    pub fn k32_current_tid() -> u32;
    pub fn k32_fls_high() -> u32;
    fn h_last_error_place() -> *mut u32;
}

/// `SetLastError`.
pub fn set_error(error: u32) {
    // SAFETY: a variable of this thread.
    unsafe { *h_last_error_place() = error };
}

pub fn set_errno(error: i32) {
    // SAFETY: only sets a variable of this thread.
    unsafe { hn_w32_set_errno(error) };
}

host_fn! {
    native pub fn hn_w32_stop(code: c_int, what: *const c_char) {
        // SAFETY: the C passes a string.
        stop(code, &unsafe { CStr::from_ptr(what) }.to_string_lossy())
    }
}

/// Calls game code from inside a Windows function and puts back the registers that function may still read.
///
/// # Safety
/// As for [`call_guest_at`].
pub unsafe fn call(ctx: *mut GuestCtx, target: u64, args: &[u64]) -> u64 {
    // SAFETY: the caller's promises. A game exception skips the second half, which is then not needed.
    unsafe {
        let c = &*ctx;
        let kept = (c.rcx, c.rdx, c.r8, c.r9, c.r10, c.r11);
        let floats: [_; 6] = std::array::from_fn(|i| c.xmm[i]);
        let result = call_guest_at(ctx, target, args);
        let c = &mut *ctx;
        (c.rcx, c.rdx, c.r8, c.r9, c.r10, c.r11) = kept;
        c.xmm[..6].copy_from_slice(&floats);
        hn_w32_set_caller(ctx);
        result
    }
}

host_fn! {
    native pub fn y0_guest_call(ctx: *mut GuestCtx, target: u64, count: c_int, args: *const u64) -> u64 {
        // SAFETY: the C passes `count` arguments; null only with 0.
        unsafe {
            let args = match count {
                0 => &[],
                _ => std::slice::from_raw_parts(args, count as usize),
            };
            call(ctx, target, args)
        }
    }
}

fn caller() -> u64 {
    // SAFETY: null, or the registers of the function that is running on this thread.
    let ctx = unsafe { hn_w32_caller() };
    if ctx.is_null() { 0 } else { asked_by(ctx) }
}

host_fn! {
    native pub fn hn_guest_alloc(size: u64, zero: c_int) -> u64 {
        memory::allocate(size, 16, zero != 0, 0, caller()).unwrap_or(0)
    }
}
host_fn! {
    native pub fn hn_guest_realloc(address: u64, size: u64, zero: c_int) -> u64 {
        if address == 0 {
            return memory::allocate(size, 16, zero != 0, 0, caller()).unwrap_or(0);
        }
        if memory::size_of(address).is_none() {
            loud_stop(&format!("a new size for {address:#x}, which is not a live block"));
        }
        memory::reallocate(address, size, 16, zero != 0, false, caller()).unwrap_or(0)
    }
}
host_fn! {
    native pub fn hn_guest_free(address: u64) -> c_int {
        (address == 0 || memory::free(address)).into()
    }
}

host_fn! {
    native pub fn hn_turn_leave() {
        setup().turns.leave()
    }
}
host_fn! {
    native pub fn hn_turn_enter() {
        setup().turns.enter()
    }
}
static COPIES_OUTSIDE: AtomicBool = AtomicBool::new(false);
/// From now on a long `memcpy` runs without the turn, as on Windows beside all other threads. For the engines whose
/// Direct3D has a thread of its own.
pub fn copy_outside() {
    COPIES_OUTSIDE.store(true, Relaxed);
}
host_fn! {
    /// 0 if the copy still has to be made: nobody asked for this, or the thread is without the turn already.
    native pub fn hn_w32_copy_outside(to: *mut u8, from: *const u8, bytes: usize) -> c_int {
        let wanted = COPIES_OUTSIDE.load(Relaxed) && hn_abi::TurnScheduler::holds_turn(setup().turns);
        if wanted {
            // SAFETY: the game's own memcpy.
            hn_turn::outside(&mut || unsafe { std::ptr::copy(from, to, bytes) });
        }
        wanted.into()
    }
}
host_fn! {
    native pub fn hn_turn_give_way() {
        setup().turns.give_way()
    }
}

/// The first function of every thread the game makes. Its argument is the C's `k32_thread`.
unsafe extern "C-unwind" fn thread_entry(ctx: *mut GuestCtx) {
    // SAFETY: called by the scheduler, with the turn, on fresh registers and a fresh game stack.
    unsafe {
        let code = k32_thread_run(ctx, (*ctx).rcx as *mut Thread);
        hn_w32_set_caller(null_mut());
        finish(ctx, code);
    }
}

/// The stack a thread or fiber gets if nobody says how much: what the main program's file asks for. Today's app asks for
/// 16 MB, the collection's own program for 5; Halo 3's text drawing alone takes most of one. Only what is touched costs
/// memory.
pub const USUAL_STACK: u64 = 16 << 20;

/// The size of a new stack. `size` is how much is usable at once, or with `whole` (STACK_SIZE_PARAM_IS_A_RESERVATION) how
/// large it can get. The first never makes a stack smaller than usual.
pub fn stack_size(size: u64, whole: bool) -> u64 {
    match size {
        0 => USUAL_STACK,
        _ if whole => size,
        _ if size < USUAL_STACK => USUAL_STACK,
        _ => size.next_multiple_of(1 << 20),
    }
}

host_fn! {
    native pub fn hn_w32_spawn(
        thread: *mut Thread, stack: u64, whole: c_int, priority: c_int, suspended: c_int,
    ) -> u32 {
        let start = ThreadStart {
            entry: thread_entry,
            argument: thread as u64,
            stack_size: stack_size(stack, whole != 0),
            priority,
            suspended: suspended != 0,
        };
        setup().turns.spawn(start).map_or(u32::MAX, |id| id.0)
    }
}
host_fn! {
    native pub fn hn_w32_turn_id() -> u32 {
        setup().turns.current_thread().0
    }
}
host_fn! {
    native pub fn hn_w32_resume(id: u32) -> c_int {
        setup().turns.resume(ThreadId(id)).is_ok().into()
    }
}
host_fn! {
    native pub fn hn_w32_forget(id: u32) {
        setup().turns.forget_when_over(ThreadId(id))
    }
}
host_fn! {
    native pub fn hn_w32_exit_thread(code: u32) {
        setup().turns.exit_thread(code)
    }
}
host_fn! {
    native pub fn hn_w32_set_priority(id: u32, priority: c_int) {
        setup().turns.set_priority(ThreadId(id), priority)
    }
}
host_fn! {
    native pub fn hn_w32_each_environment(see: unsafe extern "C-unwind" fn(u64, u32), slot: u32) {
        for block in hn_image::live_environments() {
            // SAFETY: the C's own function, with a live block.
            unsafe { see(block, slot) };
        }
    }
}
