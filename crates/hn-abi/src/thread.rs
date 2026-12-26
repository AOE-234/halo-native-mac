//! Which Windows thread the current macOS thread is.
use std::{cell::Cell, ptr::null_mut};

thread_local! {
    static ENVIRONMENT: Cell<*mut u8> = const { Cell::new(null_mut()) };
}

/// Place of the pointer to the thread blocks (`ThreadLocalStoragePointer`) in Windows' thread environment block.
const THREAD_BLOCKS: usize = 0x58;

/// Tells this thread where its Windows thread environment block is: the value `gs_base` has in its registers. hn-image
/// makes the block, and whoever starts a game thread calls this before any game code runs. Null when the thread ends.
///
/// # Safety
/// Null, or a block laid out as Windows does, valid until this is called again on the same thread.
pub unsafe fn set_thread_environment(block: *mut u8) {
    ENVIRONMENT.set(block);
}

/// What [`set_thread_environment`] was given on this thread, or null. It is a C function because a hook library that is
/// built apart from the program has no access to the program's Rust variables.
#[cfg_attr(feature = "c-exports", unsafe(export_name = "hn_thread_environment"))]
pub extern "C" fn thread_environment() -> *mut u8 {
    ENVIRONMENT.get()
}

/// What Windows code finds with `mov rax, gs:[58h]; mov rax, [rax+index*8]`: the engine's own data for this thread.
///
/// # Safety
/// `environment` is a valid thread environment block, and `index` was given out by the loader.
pub unsafe fn thread_block(environment: *const u8, index: u32) -> *mut u8 {
    // SAFETY: the caller's promise.
    unsafe {
        let blocks = environment
            .add(THREAD_BLOCKS)
            .cast::<*const *mut u8>()
            .read();
        blocks.add(index as usize).read()
    }
}
