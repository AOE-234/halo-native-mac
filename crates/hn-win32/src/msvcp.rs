//! `std::mutex` of Microsoft's C++ library. Its three functions that throw need exceptions (P1.2) and stop until then.
use crate::critical::{k32_cs_enter, k32_cs_init, k32_cs_leave};
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table, loud_stop};
use std::ffi::{CStr, c_char};

/// `_Mtx_internal_imp_t` is 80 bytes: a kind, then the lock itself, which has the size of a CRITICAL_SECTION.
const LOCK: usize = 8;
const SUCCESS: i32 = 0;

host_fn! {
    fn _Mtx_init_in_situ(mutex: *mut u8, kind: i32) {
        // SAFETY: the game's own mutex, not yet in use.
        unsafe {
            mutex.cast::<[u64; 10]>().write([0; 10]);
            mutex.cast::<i32>().write(kind);
            k32_cs_init(mutex.add(LOCK), 0);
        }
    }
}
host_fn! {
    fn _Mtx_destroy_in_situ(mutex: *mut u8) {
        // SAFETY: the game's own mutex, no longer in use.
        unsafe { mutex.cast::<[u64; 10]>().write([0; 10]) };
    }
}
host_fn! {
    fn _Mtx_lock(mutex: *mut u8) -> i32 {
        // SAFETY: a mutex made by `_Mtx_init_in_situ`.
        unsafe { k32_cs_enter(mutex.add(LOCK)) };
        SUCCESS
    }
}
host_fn! {
    fn _Mtx_unlock(mutex: *mut u8) -> i32 {
        // SAFETY: a mutex this thread has locked.
        unsafe { k32_cs_leave(mutex.add(LOCK)) };
        SUCCESS
    }
}

unsafe extern "C-unwind" fn throw_c_error(ctx: *mut GuestCtx) {
    // SAFETY: the running thread's registers.
    let code = unsafe { (*ctx).rcx } as u32;
    loud_stop(&format!(
        "unfinished function MSVCP140.dll!?_Throw_C_error@std@@YAXH@Z: std::system_error {code}"
    ))
}
unsafe extern "C-unwind" fn throw_length_error(ctx: *mut GuestCtx) {
    // SAFETY: the running thread's registers.
    let what = unsafe { (*ctx).rcx } as *const c_char;
    let what = if what.is_null() {
        c"(no words)"
    } else {
        // SAFETY: the game's own string.
        unsafe { CStr::from_ptr(what) }
    };
    let what = what.to_string_lossy();
    loud_stop(&format!(
        "unfinished function MSVCP140.dll!?_Xlength_error@std@@YAXPEBD@Z: std::length_error \"{what}\""
    ))
}
const fn throws(name: &'static str, call: hn_abi::GuestFn) -> HostFunction {
    HostFunction {
        dll: "MSVCP140.dll",
        name,
        call,
        finished: false,
    }
}

pub static MSVCP140: &[HostFunction] = host_table! {
    "MSVCP140.dll": _Mtx_init_in_situ, _Mtx_destroy_in_situ, _Mtx_lock, _Mtx_unlock
};
pub static THROWS: &[HostFunction] = &[
    throws("?_Throw_C_error@std@@YAXH@Z", throw_c_error),
    throws("?_Xlength_error@std@@YAXPEBD@Z", throw_length_error),
];
