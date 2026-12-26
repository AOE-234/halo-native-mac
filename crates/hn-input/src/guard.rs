//! Calls into Apple's frameworks that may raise an Objective-C exception, which would otherwise end the whole program.
use std::ffi::c_void;

unsafe extern "C-unwind" {
    /// `c/guard.m`.
    fn hn_input_try(f: unsafe extern "C-unwind" fn(*mut c_void), context: *mut c_void) -> bool;
}

struct Call<F, R> {
    f: Option<F>,
    result: Option<R>,
}

unsafe extern "C-unwind" fn run<F: FnOnce() -> R, R>(context: *mut c_void) {
    // SAFETY: `guarded` gives its own `Call` of these two types, and waits.
    let call = unsafe { &mut *context.cast::<Call<F, R>>() };
    if let Some(f) = call.f.take() {
        call.result = Some(f());
    }
}

/// What `f` gives, or `None` if an exception ended it. What `f` had made by then is dropped as usual.
pub(crate) fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    fn call<F: FnOnce() -> R, R>(f: F) -> Option<R> {
        let mut call = Call {
            f: Some(f),
            result: None,
        };
        // SAFETY: `run` gets the types that `call` has, and `call` outlives the call.
        let back = unsafe { hn_input_try(run::<F, R>, (&raw mut call).cast()) };
        call.result.filter(|_| back)
    }
    call(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSString, ns_string};
    use std::cell::Cell;

    #[test]
    fn an_exception_ends_the_call_and_not_the_program() {
        struct Dropped<'a>(&'a Cell<u32>);
        impl Drop for Dropped<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let dropped = Cell::new(0);
        let raise = || {
            let _made = Dropped(&dropped);
            // SAFETY: documented methods of NSException with their own arguments.
            unsafe {
                let exception: Retained<AnyObject> = msg_send![class!(NSException),
                    exceptionWithName: ns_string!("HaloTest"),
                    reason: ns_string!("the engine has stopped"),
                    userInfo: None::<&NSString>];
                let _: () = msg_send![&*exception, raise];
            }
            7
        };
        assert_eq!(guarded(raise), None);
        assert_eq!(dropped.get(), 1);
        // And everything goes on.
        assert_eq!(guarded(|| 8), Some(8));
    }
}
