//! The trials of docs/plan.md 4, P1.3, as `checks/P1.3.zsh` runs them. usage: turn_lab TRIAL [NUMBER]
//!   churn, race, forced, forced-old   short-lived threads, for the sanitizers. `race` and `forced-old` hold the planted faults
//!   waiters                           one busy thread beside 1, 3 and 6 threads in wait loops
//!   unwind                            backtraces and exceptions through the turn trampolines
use hn_abi::{
    GuestCtx, TurnScheduler, finish,
    services::{FiberId, ThreadStart},
};
use hn_turn::{
    Turns, adopt_thread, solo_give_way, solo_wait_again, solo_waiting, solo_wanted, trial,
};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    hint::black_box,
    process::exit,
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*},
    thread,
    time::{Duration, Instant},
};

static TURNS: Turns = Turns::new();
type Outcome = Result<(), String>;

/// Shared data without any protection but the turn.
struct Shared(UnsafeCell<u64>);
// SAFETY: only touched by the thread that has the turn (except by `race`, the planted fault).
unsafe impl Sync for Shared {}
impl Shared {
    fn add(&self) {
        // SAFETY: as above.
        unsafe { *self.0.get() += 1 }
    }
    fn get(&self) -> u64 {
        // SAFETY: as above.
        unsafe { *self.0.get() }
    }
}
static COUNT: Shared = Shared(UnsafeCell::new(0));

fn check(ok: bool, what: &str) -> Outcome {
    if ok { Ok(()) } else { Err(what.into()) }
}
fn look() {
    if solo_wanted.0.load(Relaxed) != 0 {
        // SAFETY: this thread has the turn.
        unsafe { solo_give_way() }
    }
}
fn work(steps: u64) {
    let mut x = steps;
    for _ in 0..steps {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    }
    black_box(x);
}
fn start(entry: hn_abi::GuestFn, argument: u64) -> ThreadStart {
    ThreadStart {
        entry,
        argument,
        stack_size: 65536,
        priority: 0,
        suspended: false,
    }
}

// --- churn ---

const STEPS: u64 = 20;
static LATE: AtomicBool = AtomicBool::new(false);

/// A game thread's function: takes a turn, counts, and gives it up in one of the ways there are, chosen at random.
unsafe extern "C-unwind" fn short_life(ctx: *mut GuestCtx) {
    // SAFETY: called by hn-turn with valid registers.
    let seed = unsafe { (*ctx).rcx };
    let mut random = seed.wrapping_mul(2_654_435_761) | 1;
    for _ in 0..STEPS {
        random = random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        COUNT.add();
        work(random >> 56);
        // SAFETY: this thread has the turn.
        match random >> 40 & 3 {
            0 => unsafe { solo_give_way() },
            1 => unsafe { solo_wait_again() },
            2 => TURNS.give_way(),
            _ => {
                TURNS.leave();
                if LATE.load(Relaxed) {
                    COUNT.add(); // the planted fault: the shared count without the turn
                }
                TURNS.enter();
            }
        }
    }
    // SAFETY: as above.
    unsafe { finish(ctx, seed as u32) }
}

fn churn(threads: u64) -> Outcome {
    trial::STACKS_ANYWHERE.store(true, Relaxed);
    trial::PAUSE_MICROSECONDS.store(300, Relaxed);
    trial::PAUSE_EVERY.store(4, Relaxed);
    adopt_thread();
    let mut wrong = 0;
    for first in (0..threads).step_by(8) {
        TURNS.enter(); // so that all eight line up, and really meet
        let ids: Vec<_> = (first..threads.min(first + 8))
            .map(|n| (n, TURNS.spawn(start(short_life, n)).expect("a thread")))
            .collect();
        while solo_waiting.0.load(Relaxed) == 0 {
            thread::yield_now();
        }
        thread::sleep(Duration::from_micros(300));
        TURNS.leave();
        for (n, id) in ids {
            wrong += u64::from(TURNS.join(id, None) != Some(n as u32));
            assert!(TURNS.forget(id));
        }
    }
    TURNS.enter();
    let count = COUNT.get();
    TURNS.leave();
    let pauses = trial::PAUSES.load(Relaxed);
    println!(
        "threads {threads}, count {count} of {}, wrong exit codes {wrong}, forced pauses {pauses}",
        threads * STEPS
    );
    check(
        LATE.load(Relaxed) || count == threads * STEPS && wrong == 0 && pauses > 0,
        "counts were lost",
    )
}

/// The next thread takes its only turn and ends, while the one before it is held up right after its exchange.
fn forced(times: u64) -> Outcome {
    trial::STACKS_ANYWHERE.store(true, Relaxed);
    trial::PAUSE_MICROSECONDS.store(2000, Relaxed);
    adopt_thread();
    let mut ended_first = 0;
    static ENDED: AtomicBool = AtomicBool::new(false);
    for _ in 0..times {
        ENDED.store(false, Relaxed);
        TURNS.enter();
        let next = thread::spawn(|| {
            struct Last;
            impl Drop for Last {
                fn drop(&mut self) {
                    ENDED.store(true, Release);
                }
            }
            thread_local!(static LAST: Last = const { Last });
            LAST.with(|_| {}); // made before hn-turn's own, so it goes after it: then the record is gone
            adopt_thread();
            TURNS.enter();
            COUNT.add();
            TURNS.leave();
        });
        while solo_waiting.0.load(Relaxed) == 0 {
            thread::sleep(Duration::from_micros(10));
        }
        trial::PAUSE_EVERY.store(1, Relaxed);
        COUNT.add();
        TURNS.leave();
        ended_first += u64::from(ENDED.load(Acquire));
        trial::PAUSE_EVERY.store(0, Relaxed);
        next.join().expect("the next thread");
    }
    let count = COUNT.get();
    println!(
        "forced cases {times}, next thread was gone before the pause ended in {ended_first}, count {count} of {}",
        2 * times
    );
    check(
        count == 2 * times && ended_first == times,
        "a case was not forced, or a count lost",
    )
}

// --- waiters ---

static STOP: AtomicBool = AtomicBool::new(false);
fn busy() -> u64 {
    adopt_thread();
    TURNS.enter();
    let mut n = 0;
    while !STOP.load(Relaxed) {
        work(64);
        n += 1;
        look();
    }
    TURNS.leave();
    n
}
fn waiting() -> u64 {
    adopt_thread();
    TURNS.enter();
    let mut n = 0;
    while !STOP.load(Relaxed) {
        if solo_waiting.0.load(Relaxed) != 0 {
            // SAFETY: this thread has the turn.
            unsafe { solo_wait_again() };
            n += 1;
        }
    }
    TURNS.leave();
    n
}
/// Work of one busy thread per nanosecond, and looks of each waiting thread per millisecond.
fn beside(waiters: usize) -> (f64, f64) {
    STOP.store(false, Relaxed);
    let begin = Instant::now();
    let (b, w) = (
        thread::spawn(busy),
        Vec::from_iter((0..waiters).map(|_| thread::spawn(waiting))),
    );
    thread::sleep(Duration::from_millis(120));
    STOP.store(true, Relaxed);
    let done = b.join().expect("busy") as f64 / begin.elapsed().as_nanos() as f64;
    let looks: u64 = w.into_iter().map(|w| w.join().expect("waiting")).sum();
    (
        done,
        looks as f64 / waiters.max(1) as f64 / begin.elapsed().as_millis() as f64,
    )
}
fn waiters(runs: u64) -> Outcome {
    let mut shares = [const { Vec::new() }; 3];
    let mut looks = [0.0; 3];
    beside(0);
    let mut before = beside(0).0;
    for _ in 0..runs {
        for (i, n) in [1, 3, 6].into_iter().enumerate() {
            let (with, seen) = beside(n);
            let after = beside(0).0;
            shares[i].push(200.0 * with / (before + after));
            looks[i] += seen / runs as f64;
            before = after;
        }
    }
    let mut ok = true;
    for (i, (n, need)) in [(1, 95.0), (3, 90.0), (6, 85.0)].into_iter().enumerate() {
        shares[i].sort_by(f64::total_cmp);
        let s = &shares[i];
        let middle = s[s.len() / 2];
        println!(
            "1 busy beside {n} waiting: median {middle:.1}% of its work alone, loss {:.1}% ({:.1} to {:.1}, {runs} runs; needs {need}%); each looks {:.1} times a ms",
            100.0 - middle,
            s[0],
            s[s.len() - 1],
            looks[i]
        );
        ok &= middle >= need;
    }
    check(ok, "too much of the busy thread's work is lost")
}

// --- unwind ---

unsafe extern "C-unwind" {
    fn _Unwind_Backtrace(
        see: extern "C" fn(*mut c_void, *mut c_void) -> i32,
        to: *mut c_void,
    ) -> i32;
    fn _Unwind_GetRegionStart(at: *mut c_void) -> usize;
    fn hn_turn_fiber_start();
}
static FRAMES: [AtomicUsize; 64] = [const { AtomicUsize::new(0) }; 64];
static SEEN: AtomicUsize = AtomicUsize::new(0);
extern "C" fn see(at: *mut c_void, _: *mut c_void) -> i32 {
    // SAFETY: the unwinder's own handle.
    let start = unsafe { _Unwind_GetRegionStart(at) };
    if let Some(f) = FRAMES.get(SEEN.fetch_add(1, Relaxed)) {
        f.store(start, Relaxed);
    }
    0
}
fn backtrace() {
    SEEN.store(0, Relaxed);
    // SAFETY: `see` only stores numbers.
    let end = unsafe { _Unwind_Backtrace(see, std::ptr::null_mut()) };
    assert_eq!(end, 5, "the walk did not reach the end of the stack");
}
fn frames() -> Vec<usize> {
    FRAMES[..SEEN.load(Relaxed).min(64)]
        .iter()
        .map(|f| f.load(Relaxed))
        .collect()
}
fn place(frames: &[usize], f: *const ()) -> Option<usize> {
    frames.iter().position(|&x| x == f as usize)
}

static FAILED: AtomicUsize = AtomicUsize::new(0);
static DROPS: AtomicU64 = AtomicU64::new(0);
const THROWS: u64 = 100_000;
fn expect(ok: bool, what: &str) {
    println!("{} {what}", if ok { "ok    " } else { "FAILED" });
    FAILED.fetch_add(usize::from(!ok), Relaxed);
}
fn both_trampolines(whose: &str, bottom: *const (), own: *const (), never: Option<*const ()>) {
    trial::when_inside(Some(backtrace));
    for (name, call) in [
        (
            "solo_give_way",
            solo_give_way as unsafe extern "C-unwind" fn(),
        ),
        ("solo_wait_again", solo_wait_again),
    ] {
        // SAFETY: this thread has the turn.
        unsafe { call() };
        let f = frames();
        let order = [
            place(&f, call as *const ()),
            place(&f, own),
            place(&f, bottom),
        ];
        let ok = order.iter().all(Option::is_some)
            && order.is_sorted()
            && never.is_none_or(|n| place(&f, n).is_none());
        expect(
            ok,
            &format!(
                "{whose}: backtrace from inside {name} reaches its first function ({} frames, places {order:?})",
                f.len()
            ),
        );
    }
    trial::when_inside(None);
}
unsafe extern "C-unwind" fn thread_with_game_code(ctx: *mut GuestCtx) {
    both_trampolines(
        "thread",
        trial::FIRST_FUNCTION_OF_A_THREAD,
        thread_with_game_code as *const (),
        None,
    );
    // An exception thrown inside the trampoline, caught by the function that called it. Callee-saved registers must be back.
    trial::when_inside(Some(|| std::panic::resume_unwind(Box::new(7u32))));
    let (mut caught, mut sum) = (0u64, 0u64);
    for i in 0..THROWS {
        let kept = black_box(i * 3);
        let result = std::panic::catch_unwind(|| {
            struct Drops;
            impl Drop for Drops {
                fn drop(&mut self) {
                    DROPS.fetch_add(1, Relaxed);
                }
            }
            let _d = Drops;
            // SAFETY: this thread has the turn.
            unsafe { solo_give_way() }
        });
        caught += u64::from(result.is_err_and(|e| e.downcast_ref() == Some(&7u32)));
        sum += kept;
    }
    trial::when_inside(None);
    expect(
        caught == THROWS && DROPS.load(Relaxed) == THROWS && sum == 3 * THROWS * (THROWS - 1) / 2,
        &format!(
            "{caught} of {THROWS} exceptions through solo_give_way caught, {} clean-ups ran",
            DROPS.load(Relaxed)
        ),
    );
    let main = TURNS.convert_thread_to_fiber(0).expect("a fiber");
    let other = TURNS
        .create_fiber(start(fiber_with_game_code, u64::from(main.0)))
        .expect("a fiber");
    TURNS.switch_to_fiber(other);
    TURNS.delete_fiber(other);
    // SAFETY: called by hn-turn with valid registers.
    unsafe { finish(ctx, 0u32) }
}
unsafe extern "C-unwind" fn fiber_with_game_code(ctx: *mut GuestCtx) {
    both_trampolines(
        "fiber",
        hn_turn_fiber_start as *const (),
        fiber_with_game_code as *const (),
        Some(trial::FIRST_FUNCTION_OF_A_THREAD),
    );
    // SAFETY: called by hn-turn with valid registers.
    TURNS.switch_to_fiber(FiberId(unsafe { (*ctx).rcx } as u32));
}
fn unwind(_: u64) -> Outcome {
    adopt_thread();
    let id = TURNS
        .spawn(start(thread_with_game_code, 0))
        .map_err(|e| e.to_string())?;
    TURNS.join(id, None);
    check(FAILED.load(Relaxed) == 0, "see above")
}

fn main() {
    hn_abi::install_fault_net();
    let words: Vec<String> = std::env::args().collect();
    let number = |usual| words.get(2).map_or(usual, |n| n.parse().expect("a number"));
    let trial = words.get(1).map_or("", String::as_str);
    let result = match trial {
        "churn" => churn(number(200)),
        "race" => {
            LATE.store(true, Relaxed);
            churn(number(200))
        }
        "forced" => forced(number(200)),
        "forced-old" => {
            trial::LOOK_AFTER_HAND_OVER.store(true, Relaxed);
            forced(number(200))
        }
        "waiters" => waiters(number(9)),
        "unwind" => unwind(0),
        _ => Err("usage: turn_lab churn|race|forced|forced-old|waiters|unwind [NUMBER]".into()),
    };
    if let Err(why) = result {
        eprintln!("{trial}: {why}");
        exit(1);
    }
    println!("{trial}: passed");
}
