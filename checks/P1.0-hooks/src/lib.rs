//! Like the default hooks, but it says which hooks ran. It uses Rust's standard library and hn-abi's Rust functions,
//! as the referee's will, to show that a separate copy of both links with the app.
use hn_abi::{
    GuestCtx, HookOriginalFn, hooks::hn_thread_environment, host_fn, loud_stop, thread_block,
};
use std::sync::Mutex;

static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn record(n: usize) {
    let mut seen = SEEN.lock().unwrap();
    seen.push(n);
    if seen.len() == 9 {
        eprintln!("other hooks ran: {seen:?}");
    }
}

macro_rules! record_and_run {
    ($($name:ident $n:literal)*) => {$(
        host_fn! {
            native pub fn $name(ctx: *mut GuestCtx, original: HookOriginalFn) {
                record($n);
                // SAFETY: passed on as given.
                unsafe { original(ctx) }
            }
        }
    )*};
}
record_and_run!(hn_hook_0 0 hn_hook_1 1 hn_hook_2 2 hn_hook_3 3 hn_hook_4 4 hn_hook_5 5 hn_hook_6 6 hn_hook_7 7 hn_hook_8 8);

host_fn! {
    native pub fn hn_thread_block(index: u32) -> *mut u8 {
        // SAFETY: only reads a variable of this thread.
        let environment = unsafe { hn_thread_environment() };
        if environment.is_null() {
            loud_stop("other hooks: no thread environment")
        }
        // SAFETY: the app gave a valid block.
        unsafe { thread_block(environment, index) }
    }
}
