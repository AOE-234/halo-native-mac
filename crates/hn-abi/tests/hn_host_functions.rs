//! Win64 calls in both directions, with a stand-in game stack.
use hn_abi::{ArgReader, GuestCtx, HostFunction, call_guest, host_fn, host_table, memory};

host_fn! {
    fn Mixed(a: u32, b: f32, c: *const u8, d: f64, e: i16, f: f32, g: u64) -> f64 {
        assert_eq!((a, b, c as u64, d, e, f, g), (0xffff_fff0, 1.5, 0x5A00_0000_1234, -2.25, -7, 0.5, u64::MAX));
        d * 2.0
    }
}
host_fn! {
    fn MinusOne() -> i32 { -1 }
}
host_fn! {
    fn EarlyReturn(a: u8) -> u8 {
        if a == 3 { return 30 }
        a
    }
}
host_fn! {
    /// Adds up `count` unnamed numbers, as `printf` would read them.
    fn Sum[ctx](count: u32) -> u64 {
        // SAFETY: the test passes `count` more arguments.
        unsafe {
            let mut args = ArgReader::new(ctx, 1);
            (0..count).map(|_| args.next::<u64>()).sum()
        }
    }
}
host_fn! {
    /// Calls back into "the game", as `qsort` does.
    fn SumTwice[ctx](a: u64, b: u64) -> u64 {
        // SAFETY: the registers are valid and the stack has room.
        unsafe { call_guest(ctx, Sum, &[5, a, b, a, b, 1]) }
    }
}
host_fn! {
    /// Uses up arguments and gives nothing back.
    fn Nothing(_a: u64) {}
}

static TABLE: &[HostFunction] = host_table! { "TEST.dll": Mixed, MinusOne; unfinished: Later };

struct Game {
    stack: Vec<u64>,
    ctx: GuestCtx,
}
impl Game {
    fn new() -> Self {
        let mut stack = vec![0xCCCC_CCCC_CCCC_CCCC; 256];
        let mut ctx = GuestCtx::new();
        ctx.rsp = stack.as_mut_ptr_range().end as u64 - 8;
        Self { stack, ctx }
    }
}

#[test]
fn arguments_come_from_the_right_places() {
    let mut game = Game::new();
    let c = &mut game.ctx;
    let entry = game.stack.as_mut_ptr() as u64 + 8 * 100;
    c.rsp = entry;
    c.rcx = 0x1234_5678_ffff_fff0; // the upper half is rubbish, as Windows allows
    c.xmm[1].0 = [u64::from(1.5f32.to_bits()) | 0xdead << 32, 9];
    c.r8 = 0x5A00_0000_1234;
    c.xmm[3].0 = [(-2.25f64).to_bits(), 9];
    // [rsp] is the return address, then 32 bytes for the first four arguments.
    game.stack[105] = 0xffff_0000 | u64::from(-7i16 as u16);
    game.stack[106] = u64::from(0.5f32.to_bits());
    game.stack[107] = u64::MAX;
    // SAFETY: registers and stack are set up as for a call.
    unsafe { Mixed(c) };
    assert_eq!(c.xmm[0].f64(), -4.5);
    assert_eq!(c.rsp, entry + 8, "the return address is gone, as after ret");
}

#[test]
fn results_are_stored_as_windows_does() {
    let mut game = Game::new();
    let before = game.ctx.rsp;
    // SAFETY: the stack has room and the functions take these arguments.
    unsafe {
        assert_eq!(call_guest(&mut game.ctx, MinusOne, &[]), 0xffff_ffff);
        assert_eq!(call_guest(&mut game.ctx, EarlyReturn, &[3]), 30);
        assert_eq!(call_guest(&mut game.ctx, EarlyReturn, &[4]), 4);
        game.ctx.rax = 77;
        assert_eq!(call_guest(&mut game.ctx, Nothing, &[1]), 77);
    }
    assert_eq!(game.ctx.rsp, before);
}

#[test]
fn calls_back_into_the_game_can_be_nested() {
    let mut game = Game::new();
    let before = game.ctx.rsp;
    // SAFETY: `game.ctx` is valid, the stack has room, and `SumTwice` takes two `u64` arguments.
    let sum = unsafe { call_guest(&mut game.ctx, SumTwice, &[10, 200]) };
    assert_eq!((sum, game.ctx.rsp), (421, before));
}

#[test]
fn the_stack_is_aligned_and_the_return_address_is_ours() {
    unsafe extern "C-unwind" fn look(ctx: *mut GuestCtx) {
        // SAFETY: called below with valid registers.
        unsafe {
            assert_eq!((*ctx).rsp % 16, 8, "Intel code expects this after a call");
            assert_eq!(((*ctx).rsp as *const u64).read(), memory::HOST_RETURN);
            hn_abi::finish(ctx, 1u32);
        }
    }
    let mut game = Game::new();
    for shift in [0, 8] {
        game.ctx.rsp -= shift;
        // SAFETY: `game.ctx` is valid, the stack has room, and `look` only checks `rsp` and the return address.
        assert_eq!(unsafe { call_guest(&mut game.ctx, look, &[0; 5]) }, 1);
    }
}

#[test]
fn the_table_knows_what_is_finished() {
    let list: Vec<_> = TABLE.iter().map(|f| (f.dll, f.name, f.finished)).collect();
    assert_eq!(
        list,
        [
            ("TEST.dll", "Mixed", true),
            ("TEST.dll", "MinusOne", true),
            ("TEST.dll", "Later", false)
        ]
    );
}
