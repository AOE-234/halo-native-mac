//! Calls the hooks by their C names, as converted code will.
use hn_abi::{
    GuestCtx, finish,
    hooks::{HOOKS, hn_thread_block},
    set_thread_environment,
};
use hn_hooks_default as _;

unsafe extern "C-unwind" fn original(ctx: *mut GuestCtx) {
    // SAFETY: called below with valid registers.
    unsafe { finish(ctx, (*ctx).rcx + 1) }
}

#[test]
fn every_hook_runs_the_original_once() {
    for (n, hook) in HOOKS.into_iter().enumerate() {
        let mut ctx = GuestCtx::new();
        (ctx.rcx, ctx.rsp) = (n as u64, 0x1000);
        // SAFETY: neither the hook nor `original` reads the stack.
        unsafe { hook(&mut ctx, original) };
        assert_eq!((ctx.rax, ctx.rsp), (n as u64 + 1, 0x1008));
    }
}

#[test]
fn a_thread_finds_its_own_block() {
    let threads: Vec<_> = (0..2)
        .map(|n| {
            std::thread::spawn(move || {
                let mut data = [n; 4];
                let blocks = [std::ptr::null_mut(), data.as_mut_ptr()];
                let mut environment = [0u64; 12];
                environment[11] = blocks.as_ptr() as u64; // offset 0x58
                // SAFETY: laid out as Windows does as far as it is read.
                unsafe {
                    set_thread_environment(environment.as_mut_ptr().cast());
                    assert!(hn_thread_block(0).is_null());
                    assert_eq!(hn_thread_block(1), data.as_mut_ptr());
                    set_thread_environment(std::ptr::null_mut());
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}
