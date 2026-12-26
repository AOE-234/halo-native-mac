//! From an address to a function.
//!
//! Converted functions: one dense table per image, from code offset to a place in the converter's list. Host functions:
//! fake addresses, [`HOST_FUNCTION_STEP`] apart, that no memory is mapped at. An unknown target stops by name.
use crate::loader::image_at;
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, enter_guest, host_fn, loud_stop,
    memory::{HOST_FUNCTION_STEP, HOST_FUNCTIONS, HOST_RETURN, IMAGES},
};
use std::{
    ptr::null_mut,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicPtr, AtomicUsize, Ordering},
    },
};

/// Far more than Windows functions, Direct3D methods and XAudio2 methods together.
const MOST: usize = 0x1_0000;
const _: () = assert!(HOST_FUNCTIONS.start + MOST as u64 * HOST_FUNCTION_STEP < HOST_FUNCTIONS.end);

static FUNCTIONS: [AtomicPtr<HostFunction>; MOST] = [const { AtomicPtr::new(null_mut()) }; MOST];
static USED: AtomicUsize = AtomicUsize::new(0);
static ADDING: Mutex<()> = Mutex::new(());

pub(crate) fn host_function(target: u64) -> Option<&'static HostFunction> {
    let offset = target.wrapping_sub(HOST_FUNCTIONS.start);
    if !offset.is_multiple_of(HOST_FUNCTION_STEP) {
        return None;
    }
    let slot = FUNCTIONS.get((offset / HOST_FUNCTION_STEP) as usize)?;
    // SAFETY: null or a leaked entry, stored after it was filled.
    unsafe { slot.load(Ordering::Acquire).as_ref() }
}

pub(crate) fn address_of(function: &HostFunction) -> u64 {
    let address = |n: usize| HOST_FUNCTIONS.start + n as u64 * HOST_FUNCTION_STEP;
    // The linker may give two short functions one body, so the name counts too.
    let same = |have: &HostFunction| {
        have.name == function.name && have.call as usize == function.call as usize
    };
    let _one_at_a_time = ADDING.lock().unwrap_or_else(PoisonError::into_inner);
    let used = USED.load(Ordering::Relaxed);
    for (n, slot) in FUNCTIONS[..used].iter().enumerate() {
        // SAFETY: entries below `used` are filled and never freed.
        if same(unsafe { &*slot.load(Ordering::Relaxed) }) {
            return address(n);
        }
    }
    if used == MOST {
        loud_stop("too many host functions for the table");
    }
    FUNCTIONS[used].store(Box::into_raw(Box::new(*function)), Ordering::Release);
    USED.store(used + 1, Ordering::Relaxed);
    address(used)
}

pub(crate) fn function_at(target: u64) -> Option<GuestFn> {
    if IMAGES.contains(&target) {
        image_at(target)?.function_at(target)
    } else {
        host_function(target).map(|f| f.call)
    }
}

/// An address in words: `halo.dll+0x1234`, `KERNEL32.dll!Sleep` or the number.
pub fn describe(address: u64) -> String {
    if address == HOST_RETURN {
        "the host".to_string()
    } else if let Some(function) = host_function(address) {
        format!("{}!{}", function.dll, function.name)
    } else if let Some(image) = image_at(address) {
        format!("{}+{:#x}", image.name(), address - image.base())
    } else {
        format!("{address:#x}")
    }
}

#[cold]
fn unknown(target: u64, caller: Option<u64>) -> ! {
    let from = caller.map_or_else(String::new, |at| format!(", called from {}", describe(at)));
    loud_stop(&format!("unknown call target {}{from}", describe(target)))
}

host_fn! {
    /// Declared and explained in `hn_abi::hooks`.
    native pub fn hn_call_guest(ctx: *mut GuestCtx, target: u64) {
        match function_at(target) {
            // SAFETY: passed on as the caller set it up.
            Some(function) => unsafe { enter_guest(ctx, function) },
            None => unknown(target, None),
        }
    }
}

host_fn! {
    /// For converted code: a call or jump through a pointer, with the real return address already at `[rsp]`.
    native pub fn hn_dispatch(ctx: *mut GuestCtx, target: u64) {
        // SAFETY: the registers and stack are as the target expects.
        unsafe {
            match function_at(target) {
                Some(function) => function(ctx),
                None => unknown(target, Some(((*ctx).rsp as *const u64).read())),
            }
        }
    }
}

/// The function at an address, or null: the look-up of [`hn_dispatch`] alone, for converted code that keeps the answer.
#[unsafe(no_mangle)]
pub extern "C" fn hn_guest_function(target: u64) -> Option<GuestFn> {
    function_at(target)
}
