//! The open functions with handlers, as converted code keeps them (`include/hn_eh.h`), and game memory.
use crate::raise::Flight;
use hn_abi::GuestCtx;
use std::{ffi::c_void, mem::offset_of, ptr::null_mut};

pub const CXX: u8 = 1;
pub const SEH: u8 = 2;

#[repr(C)]
pub struct Function {
    pub base: u64,
    pub start: u32,
    pub info: u32,
    pub kind: u8,
    pub funclet: u8,
}

#[repr(C)]
pub struct Frame {
    pub prev: *mut Frame,
    function: *const Function,
    /// The game's stack pointer in the body of the function.
    pub rsp: u64,
    /// What Windows calls the establisher frame.
    pub frame: u64,
    pub native: *mut c_void,
    pub caught: *mut Flight,
    pub resume: u64,
    pub outer: i32,
    pub cleaning: u32,
}

const _: () = {
    assert!(size_of::<Function>() == 24 && size_of::<Frame>() == 64);
    assert!(offset_of!(Function, info) == 12 && offset_of!(Function, kind) == 16);
    assert!(offset_of!(Frame, rsp) == 16 && offset_of!(Frame, caught) == 40);
    assert!(offset_of!(Frame, outer) == 56);
};

impl Frame {
    /// Where the function goes on after the call it is in: the return address on the game's stack.
    pub fn place(&self) -> u64 {
        // SAFETY: an open function that is waiting for a call has pushed this address, and nothing takes it off before the
        // called function returns.
        unsafe { read(self.rsp - 8) }
    }
    pub fn function(&self) -> &'static Function {
        // SAFETY: a constant beside the converted function.
        unsafe { &*self.function }
    }
}

/// The open functions of the fiber these registers belong to, newest first.
///
/// # Safety
/// `ctx` belongs to the running fiber, and no function in the list ends while the list is used.
pub unsafe fn open_functions(ctx: *const GuestCtx) -> impl Iterator<Item = *mut Frame> {
    // SAFETY: the caller's promise.
    let mut next = unsafe { (*ctx).host }.cast::<Frame>();
    std::iter::from_fn(move || {
        let frame = next;
        if frame.is_null() {
            return None;
        }
        // SAFETY: as above.
        next = unsafe { (*frame).prev };
        Some(frame)
    })
}

pub fn set_newest(ctx: *mut GuestCtx, frame: *mut Frame) {
    // SAFETY: the running fiber's registers.
    unsafe {
        (*ctx).host = if frame.is_null() {
            null_mut()
        } else {
            frame.cast()
        }
    };
}

/// # Safety
/// `at` is readable game memory. It need not be aligned.
pub unsafe fn read<T: Copy>(at: u64) -> T {
    // SAFETY: the caller's promise.
    unsafe { (at as *const T).read_unaligned() }
}

/// # Safety
/// `at` is writable game memory. It need not be aligned.
pub unsafe fn write<T>(at: u64, value: T) {
    // SAFETY: the caller's promise.
    unsafe { (at as *mut T).write_unaligned(value) }
}
