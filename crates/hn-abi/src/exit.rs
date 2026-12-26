//! How the program ends when it cannot go on: a sentence on stderr and an exit code. Never an abort.
use std::ffi::{CStr, c_char};

/// AddressSanitizer, ThreadSanitizer or UBSan found something (test builds, set through their options).
pub const EXIT_SANITIZER: i32 = 66;
/// An unknown or unfinished function or call target, or a throw nobody catches.
pub const EXIT_UNKNOWN: i32 = 70;
/// A pipeline that was not built ahead, or a pass shape that is not on the warm-up list.
pub const EXIT_MISSING_PIPELINE: i32 = 71;
/// A Rust panic.
pub const EXIT_RUST_PANIC: i32 = 72;
/// `std::terminate` (set by hn-eh, which owns the C++ side).
pub const EXIT_STD_TERMINATE: i32 = 73;
/// An abort, caught by the net.
pub const EXIT_ABORT: i32 = 74;
/// Any other fault, caught by the net.
pub const EXIT_FAULT: i32 = 75;

/// Prints `stop CODE: WHAT` and ends the program at once with that code. No clean-up runs, because other threads may
/// be in the middle of anything.
pub fn stop(code: i32, what: &str) -> ! {
    stop_bytes(code, what.as_bytes())
}

/// For anything unknown or unfinished: names it and ends with [`EXIT_UNKNOWN`].
pub fn loud_stop(name: &str) -> ! {
    stop(EXIT_UNKNOWN, name)
}

/// [`loud_stop`] for converted C. A null name is printed as "(no name)".
///
/// # Safety
/// `name` is null or a C string.
#[cfg_attr(feature = "c-exports", unsafe(export_name = "hn_loud_stop"))]
pub unsafe extern "C" fn hn_loud_stop(name: *const c_char) -> ! {
    let name = if name.is_null() {
        c"(no name)"
    } else {
        // SAFETY: the caller's promise.
        unsafe { CStr::from_ptr(name) }
    };
    stop_bytes(EXIT_UNKNOWN, name.to_bytes())
}

fn stop_bytes(code: i32, what: &[u8]) -> ! {
    // One write, so that two threads that stop together do not mix their words.
    let mut line = format!("stop {code}: ").into_bytes();
    line.extend_from_slice(what);
    line.push(b'\n');
    write_stderr(&line);
    end(code)
}

/// Safe to call from a signal handler.
pub(crate) fn write_stderr(mut rest: &[u8]) {
    while !rest.is_empty() {
        // SAFETY: the pointer and length are those of a live slice.
        let n = unsafe { libc::write(libc::STDERR_FILENO, rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(n) {
            Ok(0) => return,
            Ok(n) => rest = rest.get(n..).unwrap_or_default(),
            // SAFETY: errno of this thread, set by the write that just failed.
            Err(_) if unsafe { *libc::__error() } == libc::EINTR => {}
            Err(_) => return,
        }
    }
}

/// Safe to call from a signal handler.
pub(crate) fn end(code: i32) -> ! {
    // SAFETY: `_exit` has no conditions.
    unsafe { libc::_exit(code) }
}
