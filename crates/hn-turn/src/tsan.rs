//! ThreadSanitizer keeps a list of open functions for each stack, so it has to hear of every switch between stacks. In a
//! build with `--cfg hn_tsan` this tells it. In every other build there is nothing here.
//!
//! That build also leaves the game's fixed addresses alone (here, in hn-image and in hn-win32), because ThreadSanitizer
//! can only follow the low part of memory.
#[cfg(hn_tsan)]
mod on {
    use std::{ffi::c_void, ptr::null_mut};

    unsafe extern "C" {
        fn __tsan_get_current_fiber() -> *mut c_void;
        fn __tsan_create_fiber(flags: u32) -> *mut c_void;
        fn __tsan_destroy_fiber(fiber: *mut c_void);
        fn __tsan_switch_to_fiber(fiber: *mut c_void, flags: u32);
    }

    pub struct Stack {
        name: *mut c_void,
        made_here: bool,
    }
    impl Stack {
        pub fn none() -> Self {
            Self {
                name: null_mut(),
                made_here: false,
            }
        }
        /// The stack we are on.
        pub fn current() -> Self {
            Self {
                // SAFETY: no conditions.
                name: unsafe { __tsan_get_current_fiber() },
                made_here: false,
            }
        }
        pub fn new() -> Self {
            Self {
                // SAFETY: no conditions.
                name: unsafe { __tsan_create_fiber(0) },
                made_here: true,
            }
        }
        /// The very next step has to be the switch itself. Inlined, so that no function ends in between.
        ///
        /// # Safety
        /// The stack exists and does not run.
        #[inline(always)]
        pub unsafe fn switch_to(&self) {
            // SAFETY: the caller's promise.
            unsafe {
                if self.name != __tsan_get_current_fiber() {
                    __tsan_switch_to_fiber(self.name, 0);
                }
            }
        }
    }
    impl Drop for Stack {
        fn drop(&mut self) {
            if self.made_here {
                // SAFETY: made by `new`, and nobody is on a stack that is dropped.
                unsafe { __tsan_destroy_fiber(self.name) };
            }
        }
    }
}

#[cfg(not(hn_tsan))]
mod on {
    pub struct Stack;
    impl Stack {
        pub fn none() -> Self {
            Self
        }
        pub fn current() -> Self {
            Self
        }
        pub fn new() -> Self {
            Self
        }
        /// # Safety
        /// None here.
        #[inline(always)]
        pub unsafe fn switch_to(&self) {}
    }
}

pub use on::Stack;
