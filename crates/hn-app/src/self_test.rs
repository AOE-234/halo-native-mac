//! Checks that the linked parts fit together. Needs no game file.
use hn_abi::{
    GuestCtx, call_guest,
    hooks::{HOOKS, hn_thread_block},
    host_fn, net_is_installed, set_thread_environment,
};

host_fn! {
    fn Double(value: u64) -> u64 { value * 2 }
}

/// Stands for a place where converted code calls a hook: `hn_hook_N(ctx, Double)`.
unsafe extern "C-unwind" fn hooked_double<const N: usize>(ctx: *mut GuestCtx) {
    // SAFETY: called with valid registers, which are passed on.
    unsafe { HOOKS[N](ctx, Double) }
}

pub fn run() -> Result<(), String> {
    if !net_is_installed() {
        return Err("the fault net is not installed".into());
    }
    let mut stack = [0u64; 64];
    let mut ctx = GuestCtx::new();
    let top = stack.as_mut_ptr_range().end as u64;
    ctx.rsp = top;
    let places = [
        hooked_double::<0>,
        hooked_double::<1>,
        hooked_double::<2>,
        hooked_double::<3>,
        hooked_double::<4>,
        hooked_double::<5>,
        hooked_double::<6>,
        hooked_double::<7>,
        hooked_double::<8>,
    ];
    for (n, place) in places.into_iter().enumerate() {
        // SAFETY: the registers and the stack above are valid for one small call.
        let got = unsafe { call_guest(&mut ctx, place, &[n as u64 + 100]) };
        if got != 2 * (n as u64 + 100) || ctx.rsp != top {
            return Err(format!("hook {n} returned {got}"));
        }
    }

    let mut data = [7u8, 0];
    let blocks = [std::ptr::null_mut(), data.as_mut_ptr()];
    let mut environment = [0u64; 16];
    environment[0x58 / 8] = blocks.as_ptr() as u64;
    // SAFETY: laid out as Windows does as far as `hn_thread_block` reads, and taken back below.
    let found = unsafe {
        set_thread_environment(environment.as_mut_ptr().cast());
        let found = hn_thread_block(1);
        set_thread_environment(std::ptr::null_mut());
        found
    };
    if found != data.as_mut_ptr() {
        return Err("hn_thread_block found the wrong block".into());
    }
    Ok(())
}
