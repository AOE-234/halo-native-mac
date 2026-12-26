//! Exceptions of the game: C++ `throw`, Windows' `__try`, and `setjmp`.
//!
//! The converter (`convert/eh.py`) makes C++ of every function that handles exceptions; `include/hn_eh.h` is what it and
//! this crate agree on, and `raise.rs` tells the story. Before any image is loaded, the program calls [`install_net`] and
//! hands [`functions`] to `hn_win32::provide`.
//!
//! Everything that would be `std::terminate` ends with exit code 70 and a sentence, before anything native is thrown: a
//! throw nobody catches, one that would leave clean-up code, a filter or a function that throws nothing, and a macOS stack
//! that does not lead to the function that catches.
mod cast;
mod errors;
mod frame;
mod jump;
mod raise;
mod tables;
mod unwind;
mod vectored;

pub use raise::{hn_eh_catch, hn_eh_land, hn_eh_lost, install_net};

use frame::read;
use hn_abi::{GuestCtx, HostFunction, finish, host_fn, host_table, loud_stop};
use hn_image::{Loader, describe};
use jump::{__intrinsic_setjmp, longjmp};
use raise::{Flight, is_cleaning, raise, return_address};
use tables::Object;
use unwind::{RtlCaptureContext, RtlLookupFunctionEntry, RtlVirtualUnwind};
use vectored::{AddVectoredExceptionHandler, RemoveVectoredExceptionHandler};

host_fn! {
    fn _CxxThrowException[ctx](object: u64, info: u64) {
        let from = return_address(ctx);
        let base = match Loader.image_at(info) {
            Some(image) => image.base(),
            None if info == 0 => 0,
            None => loud_stop(&format!("a throw at {} with a type outside every image", describe(from))),
        };
        // SAFETY: called by game code. Nothing lies below the return address.
        unsafe { raise(ctx, Flight::cxx(Object { at: object, info, base }, from), (*ctx).rsp) }
    }
}

host_fn! {
    fn RaiseException[ctx](code: u32, flags: u32, count: u32, values: *const u64) {
        /// Tells a debugger the name of a thread.
        const THREAD_NAME: u32 = 0x406D_1388;
        if code == THREAD_NAME {
            return;
        }
        let count = if values.is_null() { 0 } else { u64::from(count.min(15)) };
        // SAFETY: `count` values of the game's.
        let values = (0..count).map(|k| unsafe { read(values as u64 + 8 * k) }).collect();
        // SAFETY: as for `_CxxThrowException`.
        unsafe { raise(ctx, Flight::new(code, flags & 1, return_address(ctx), values), (*ctx).rsp) }
    }
}

/// Windows calls these itself; here `raise.rs` reads their tables instead. No engine calls one by name.
macro_rules! never_called {
    ($($dll:literal $name:literal $call:ident;)*) => {
        $(unsafe extern "C-unwind" fn $call(ctx: *mut GuestCtx) {
            loud_stop(&format!(concat!($name, " was called at {}, but its table is read without it"), describe(return_address(ctx))))
        })*
        static HANDLERS: &[HostFunction] = &[$(HostFunction { dll: $dll, name: $name, call: $call, finished: true }),*];
    };
}
never_called! {
    "VCRUNTIME140.dll" "__CxxFrameHandler3" cxx_frame_handler;
    "VCRUNTIME140.dll" "__C_specific_handler" c_specific_handler;
    "KERNEL32.dll" "RtlUnwindEx" unwind_ex;
}

unsafe extern "C-unwind" fn uncaught_exception(ctx: *mut GuestCtx) {
    // SAFETY: called by game code.
    unsafe { finish(ctx, u8::from(is_cleaning(ctx))) }
}
static UNCAUGHT: &[HostFunction] = &[HostFunction {
    dll: "MSVCP140.dll",
    name: "?uncaught_exception@std@@YA_NXZ",
    call: uncaught_exception,
    finished: true,
}];

static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": RaiseException, RtlCaptureContext, RtlLookupFunctionEntry, RtlVirtualUnwind,
        AddVectoredExceptionHandler, RemoveVectoredExceptionHandler
};
static RUNTIME: &[HostFunction] = host_table! {
    "VCRUNTIME140.dll": _CxxThrowException, __intrinsic_setjmp, longjmp
};

/// Every Windows function of this part, for `hn_win32::provide`.
pub fn functions() -> Vec<HostFunction> {
    [
        HANDLERS,
        KERNEL32,
        RUNTIME,
        UNCAUGHT,
        cast::CAST,
        errors::THROWS,
    ]
    .concat()
}
