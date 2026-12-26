//! Threads and fibers through the trait, as hn-win32 will use them.
use hn_abi::{
    GuestCtx, HostFunction, HostResult, ImageLoader, TurnScheduler, Win32Host,
    image::ConvertedImage,
    memory::{MemoryRange, THREADS},
    services::{FiberId, ThreadId, ThreadStart},
    thread_environment,
};
use hn_turn::{Turns, adopt_thread, has_signal_stack};
use std::{
    path::Path,
    ptr::NonNull,
    sync::atomic::{AtomicU32, AtomicU64, Ordering::*},
    time::Duration,
};

/// Makes empty thread environment blocks and counts them.
struct Blocks;
static LIVE: AtomicU32 = AtomicU32::new(0);
impl ImageLoader for Blocks {
    fn load(
        &self,
        _: &'static ConvertedImage,
        _: &Path,
        _: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        unreachable!()
    }
    fn function_at(&self, _: u64) -> Option<hn_abi::GuestFn> {
        unreachable!()
    }
    fn address_of(&self, _: &HostFunction) -> u64 {
        unreachable!()
    }
    fn export(&self, _: u64, _: &str) -> Option<u64> {
        unreachable!()
    }
    fn create_thread_environment(&self, _: MemoryRange) -> HostResult<NonNull<u8>> {
        LIVE.fetch_add(1, SeqCst);
        Ok(NonNull::from(Box::leak(Box::new([0u64; 32]))).cast())
    }
    unsafe fn free_thread_environment(&self, block: NonNull<u8>) {
        LIVE.fetch_sub(1, SeqCst);
        // SAFETY: made above.
        drop(unsafe { Box::from_raw(block.as_ptr().cast::<[u64; 32]>()) });
    }
}

fn turns() -> &'static Turns {
    static TURNS: std::sync::LazyLock<Turns> = std::sync::LazyLock::new(|| {
        let turns = Turns::new();
        turns.use_images(&Blocks);
        turns
    });
    adopt_thread();
    &TURNS
}
fn start(entry: hn_abi::GuestFn, argument: u64) -> ThreadStart {
    ThreadStart {
        entry,
        argument,
        stack_size: 0,
        priority: 0,
        suspended: false,
    }
}
/// What `gs:[at]` gives the game.
fn block(at: usize) -> u64 {
    // SAFETY: the current thread's block, 256 bytes long.
    unsafe { thread_environment().add(at).cast::<u64>().read() }
}
fn float_rules() -> u64 {
    let v;
    // SAFETY: only reads.
    unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) v) };
    v
}

unsafe extern "C-unwind" fn answers(ctx: *mut GuestCtx) {
    // SAFETY: called by hn-turn with valid registers.
    let c = unsafe { &*ctx };
    let ok = turns().holds_turn()
        && has_signal_stack()
        && THREADS.contains(&c.rsp)
        && (block(0x10)..block(0x08)).contains(&c.rsp)
        && c.gs_base == thread_environment() as u64
        && float_rules() & 2 != 0
        && c.rsp % 16 == 8;
    // SAFETY: as above.
    unsafe { hn_abi::finish(ctx, if ok { c.rcx as u32 + 1 } else { 0 }) }
}

#[test]
fn a_thread_runs_and_returns_its_code() {
    let t = turns();
    let id = t.spawn(start(answers, 41)).unwrap();
    assert_eq!(t.join(id, None), Some(42));
    assert!(t.forget(id));
}

#[test]
fn a_suspended_thread_waits_for_resume() {
    let t = turns();
    let id = t
        .spawn(ThreadStart {
            suspended: true,
            priority: -15,
            ..start(answers, 1)
        })
        .unwrap();
    assert_eq!(t.join(id, Some(Duration::from_millis(20))), None);
    assert_eq!(t.priority(id), -15);
    t.set_priority(id, 2);
    assert_eq!(t.priority(id), 2);
    t.resume(id).unwrap();
    // With the turn in our hands, waiting has to give it up.
    t.enter();
    assert_eq!(t.join(id, None), Some(2));
    assert!(t.holds_turn());
    t.leave();
    assert!(t.resume(ThreadId(9_999_999)).is_err());
}

#[test]
fn a_foreign_thread_gets_a_signal_stack_and_a_number() {
    let t = turns();
    assert!(has_signal_stack());
    assert_eq!(t.current_thread(), t.current_thread());
}

/// As hn-audio's mixer does it on its own thread.
fn take_the_class_for_sound() {
    unsafe extern "C" {
        fn thread_policy_set(thread: u32, policy: u32, info: *const u32, count: u32) -> i32;
    }
    // Every 10 ms, 1 ms of work, done within 5 ms, in ticks of 24 a microsecond.
    let ask = [240_000u32, 24_000, 120_000, 1];
    // SAFETY: changes only this thread's own class.
    let result = unsafe {
        let me = libc::pthread_mach_thread_np(libc::pthread_self());
        thread_policy_set(me, 2, ask.as_ptr(), 4)
    };
    assert_eq!(result, 0);
}
fn has_the_class_for_sound() -> bool {
    unsafe extern "C" {
        fn thread_policy_get(
            thread: u32,
            policy: u32,
            info: *mut u32,
            count: *mut u32,
            get_default: *mut i32,
        ) -> i32;
    }
    let (mut policy, mut count, mut only_the_default) = ([0u32; 4], 4, 0);
    // SAFETY: only asks.
    let result = unsafe {
        let me = libc::pthread_mach_thread_np(libc::pthread_self());
        thread_policy_get(
            me,
            2,
            policy.as_mut_ptr(),
            &mut count,
            &mut only_the_default,
        )
    };
    result == 0 && only_the_default == 0 && policy[0] == 240_000
}
unsafe extern "C-unwind" fn makes_sound(ctx: *mut GuestCtx) {
    let t = turns();
    take_the_class_for_sound();
    let mut ok = true;
    for _ in 0..20 {
        adopt_thread();
        t.set_priority(t.current_thread(), 2);
        t.give_way();
        t.leave();
        t.enter();
        ok &= has_the_class_for_sound() && float_rules() & 2 != 0;
    }
    // SAFETY: called by hn-turn with valid registers.
    unsafe { hn_abi::finish(ctx, u32::from(ok)) }
}
#[test]
fn the_class_for_sound_is_never_taken_away() {
    let t = turns();
    let id = t.spawn(start(makes_sound, 0)).unwrap();
    assert_eq!(t.join(id, None), Some(1));
    // Also when the thread had it before hn-turn knew it.
    let foreign = std::thread::spawn(|| {
        take_the_class_for_sound();
        let t = turns();
        t.enter();
        t.leave();
        has_the_class_for_sound() && has_signal_stack() && float_rules() & 2 != 0
    });
    assert!(foreign.join().unwrap());
}

#[test]
fn a_thread_nobody_asks_about_is_forgotten_when_it_ends() {
    let t = turns();
    t.enter(); // so that it cannot end yet
    let id = t.spawn(start(answers, 1)).unwrap();
    t.forget_when_over(id);
    assert!(t.resume(id).is_ok(), "still known while it runs");
    t.leave();
    // `resume` leaves a running thread alone and refuses one that nobody knows.
    let gone = (0..2000).any(|_| {
        std::thread::sleep(Duration::from_millis(1));
        t.resume(id).is_err()
    });
    assert!(gone);
}

unsafe extern "C-unwind" fn leaves_early(_: *mut GuestCtx) {
    turns().exit_thread(7)
}
#[test]
fn exit_thread_ends_it_from_the_middle() {
    let t = turns();
    let id = t.spawn(start(leaves_early, 0)).unwrap();
    assert_eq!(t.join(id, None), Some(7));
}

// --- fibers ---

static MAIN: AtomicU32 = AtomicU32::new(0);
static SUM: AtomicU64 = AtomicU64::new(0);

/// Adds its argument each time it gets to run.
unsafe extern "C-unwind" fn adds(ctx: *mut GuestCtx) {
    let t = turns();
    // SAFETY: called by hn-turn with valid registers.
    let (n, rsp) = unsafe { ((*ctx).rcx, (*ctx).rsp) };
    let mut rounds = 0.0f64;
    loop {
        // SAFETY: as above.
        assert_eq!(unsafe { (*ctx).gs_base }, thread_environment() as u64);
        // The game finds its argument at gs:[20h], and its stack at gs:[8] and gs:[10h].
        // SAFETY: the fiber's own block.
        assert_eq!(unsafe { *(block(0x20) as *const u64) }, n);
        assert_eq!(
            t.fiber_address(t.current_fiber().unwrap()),
            Some(block(0x20))
        );
        assert!((block(0x10)..block(0x08)).contains(&rsp));
        assert!(float_rules() & 2 != 0);
        rounds += 0.5; // kept in a register across the switch
        SUM.fetch_add(n, SeqCst);
        t.switch_to_fiber(FiberId(MAIN.load(SeqCst)));
        if rounds == 500.0 {
            // SAFETY: as above.
            return unsafe { hn_abi::finish(ctx, 0u32) }; // ends the thread
        }
    }
}
unsafe extern "C-unwind" fn runs_fibers(ctx: *mut GuestCtx) {
    let t = turns();
    assert!(t.convert_fiber_to_thread().is_err());
    let main = t.convert_thread_to_fiber(5).unwrap();
    assert!(t.convert_thread_to_fiber(5).is_err());
    MAIN.store(main.0, SeqCst);
    let all: Vec<_> = (1..=3)
        .map(|n| t.create_fiber(start(adds, n)).unwrap())
        .collect();
    assert_eq!(t.fiber_at(t.fiber_address(all[1]).unwrap()), Some(all[1]));
    for round in 1..=1000u64 {
        all.iter().for_each(|&f| t.switch_to_fiber(f));
        t.give_way(); // a hand-over in between
        assert_eq!(SUM.load(SeqCst), 6 * round);
    }
    // SAFETY: this fiber's block.
    assert_eq!(unsafe { *(block(0x20) as *const u64) }, 5);
    t.delete_fiber(all[1]);
    t.delete_fiber(all[2]);
    assert_eq!(t.fiber_address(all[2]), None);
    t.convert_fiber_to_thread().unwrap();
    assert_eq!(block(0x20), 0);
    // Back to a fiber, and this time the other one's function returns: that ends the whole thread with 0.
    MAIN.store(t.convert_thread_to_fiber(5).unwrap().0, SeqCst);
    t.switch_to_fiber(all[0]);
    // SAFETY: called by hn-turn with valid registers.
    unsafe { hn_abi::finish(ctx, 99u32) }
}
#[test]
fn fibers_keep_their_stacks_and_registers() {
    let t = turns();
    let other = t.spawn(start(answers, 1)).unwrap(); // somebody to hand over to
    let id = t.spawn(start(runs_fibers, 0)).unwrap();
    assert_eq!(t.join(id, None), Some(0));
    assert_eq!(t.join(other, None), Some(2));
}

static STAGE: AtomicU32 = AtomicU32::new(0);
fn until(stage: u32) {
    let began = std::time::Instant::now();
    while STAGE.load(SeqCst) < stage {
        assert!(began.elapsed() < Duration::from_secs(20), "no {stage}");
        std::hint::spin_loop();
    }
}
unsafe extern "C-unwind" fn works_outside(ctx: *mut GuestCtx) {
    let t = turns();
    let mut rounds = 0;
    hn_turn::outside(&mut || {
        assert!(!t.holds_turn());
        STAGE.store(1, SeqCst);
        until(2); // the other one has the turn now, and keeps it
        for _ in 0..1000 {
            // What converted code does in its loops when it is asked to hand over.
            // SAFETY: this thread's own call; out here it does nothing.
            unsafe { hn_turn::solo_give_way() };
            rounds += 1;
        }
        STAGE.store(3, SeqCst);
        // For what does need the turn: this waits until the other one has left.
        assert!(t.inside(|| t.holds_turn()));
        assert_eq!(STAGE.load(SeqCst), 4);
        assert!(!t.holds_turn());
    });
    assert!(t.holds_turn());
    assert_eq!(t.inside(|| 7), 7); // nothing to take: it has the turn
    assert!(t.holds_turn());
    // SAFETY: called by hn-turn with valid registers.
    unsafe { hn_abi::finish(ctx, rounds) }
}
#[test]
fn work_outside_goes_on_while_another_thread_has_the_turn() {
    let t = turns();
    let id = t.spawn(start(works_outside, 0)).unwrap();
    until(1);
    t.enter();
    STAGE.store(2, SeqCst);
    until(3);
    std::thread::sleep(Duration::from_millis(5));
    STAGE.store(4, SeqCst);
    t.leave();
    assert_eq!(t.join(id, None), Some(1000));
}

#[test]
fn unwinding_inside_while_outside_restores_state() {
    let t = turns();
    t.enter();
    // Case 1: caught inside `outside` — `inside` drops its guard and returns outside cleanly.
    hn_turn::outside(&mut || {
        assert!(!t.holds_turn());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            t.inside(|| {
                assert!(t.holds_turn());
                panic!("simulated guest unwind inside");
            });
        }));
        assert!(caught.is_err());
        assert!(!t.holds_turn());
        // Entering `inside` again works cleanly, proving outside state was restored.
        assert!(t.inside(|| t.holds_turn()));
        assert!(!t.holds_turn());
    });
    assert!(t.holds_turn());

    // Case 2: unwinding straight through both `inside` and `outside` restores the turn cleanly.
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hn_turn::outside(&mut || {
            t.inside(|| {
                assert!(t.holds_turn());
                panic!("simulated guest unwind through outside");
            });
        });
    }));
    assert!(caught.is_err());
    assert!(t.holds_turn());
    t.leave();
}
