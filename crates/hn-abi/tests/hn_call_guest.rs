//! The stack rule of `hn_call_guest`, with a stand-in for hn-image's function that finds one address.
use hn_abi::{
    GuestCtx, enter_guest, finish,
    hooks::{self, call_guest_at},
    host_fn, loud_stop,
    memory::HOST_RETURN,
};

const TARGET: u64 = 0x5A00_0000_1000;

host_fn! {
    /// What hn-image will do: find the function, then `enter_guest`.
    native pub fn hn_call_guest(ctx: *mut GuestCtx, target: u64) {
        if target != TARGET {
            loud_stop("unknown target")
        }
        // SAFETY: passed on as given.
        unsafe { enter_guest(ctx, look) }
    }
}

/// Reports in registers what a game function finds when it starts.
unsafe extern "C-unwind" fn look(ctx: *mut GuestCtx) {
    // SAFETY: called below with valid registers and stack.
    unsafe {
        let rsp = (*ctx).rsp;
        (*ctx).r10 = rsp;
        (*ctx).r11 = (rsp as *const u64).read();
        let fifth = ((rsp + 0x28) as *const u64).read();
        finish(ctx, (*ctx).rcx + fifth);
    }
}

/// The start of the free part, on a 16-byte line, with 32 words above and below it.
fn line(stack: &mut [u64; 66]) -> u64 {
    (&raw mut stack[33] as u64) & !15
}

#[test]
fn it_pushes_the_return_address_and_the_caller_sees_no_change() {
    let mut stack = [0xCCCC_CCCC_CCCC_CCCC; 66];
    let s = line(&mut stack);
    let mut ctx = GuestCtx::new();
    (ctx.rsp, ctx.rcx) = (s, 40);
    // SAFETY: inside `stack`, and set up as the rule says: the fifth argument is at [S+0x20].
    unsafe {
        ((s + 0x20) as *mut u64).write(2);
        hooks::hn_call_guest(&mut ctx, TARGET);
    }
    assert_eq!(ctx.rsp, s, "net change 0, as after `call`");
    assert_eq!(ctx.r10, s - 8, "the target starts 8 lower");
    assert_eq!(ctx.r11, HOST_RETURN, "with our return address there");
    assert_eq!(ctx.rax, 42);
}

#[test]
fn with_arguments_from_any_stack() {
    for shift in [0, 8] {
        let mut stack = [0; 66];
        let before = line(&mut stack) + shift;
        let mut ctx = GuestCtx::new();
        ctx.rsp = before;
        // SAFETY: the registers are valid and the stack has room.
        let sum = unsafe { call_guest_at(&mut ctx, TARGET, &[40, 0, 0, 0, 2]) };
        assert_eq!((sum, ctx.rsp), (42, before));
        assert_eq!(ctx.r10 % 16, 8, "Intel code expects this after a call");
        assert_eq!(ctx.r11, HOST_RETURN);
    }
}
