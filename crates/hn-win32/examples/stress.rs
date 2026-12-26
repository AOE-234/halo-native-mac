//! Four game threads that use files, events, threads, fibers and locks at once, all through the addresses an engine would
//! call and with hn-turn's real turns. For `checks/P2.2.zsh`, which also runs it under ThreadSanitizer.
//! usage: stress SECONDS [race]      `race` has a planted fault that ThreadSanitizer must find: game memory without the turn
#[path = "../tests/game/mod.rs"]
mod game;

use game::{Game, TURNS, address, counts_as_intel, game, put, word};
use hn_abi::{GuestCtx, TurnScheduler, finish};
use hn_turn::{has_signal_stack, solo_give_way, solo_wanted};
use std::{
    process::exit,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

const WORKERS: u64 = 4;
const PATIENCE: u64 = 20_000;
const FILE: u64 = 0x3000;

// The shared block, in 8-byte words. Plain game memory: only the turn and the game's own locks protect it.
const SLIM: u64 = 0;
const SECTION: u64 = 8; // 5 words
const SEMAPHORE: u64 = 48;
const SLOT: u64 = 56;
const STOP: u64 = 64;
const BY_SLIM: u64 = 72;
const BY_SECTION: u64 = 80;
const BY_CHILDREN: u64 = 88;
const UNTIL: u64 = 96;
const EVENTS: u64 = 104; // 4 words
const HANDLES: u64 = 136; // 4 words
const NEXT: u64 = 168;
const RACED: u64 = 176;

/// For the watchdog and the last line.
static ROUNDS: AtomicU64 = AtomicU64::new(0);
static CHILDREN: AtomicU64 = AtomicU64::new(0);
static SWITCHES: AtomicU64 = AtomicU64::new(0);
static RACE: AtomicBool = AtomicBool::new(false);

/// A look at the turn, as converted code has one in every loop.
fn look() {
    if solo_wanted.0.load(Relaxed) != 0 {
        // SAFETY: this thread has the turn.
        unsafe { solo_give_way() }
    }
}
fn wait(g: &Game, handle: u64) {
    let result = g.call("WaitForSingleObject", &[handle, PATIENCE]);
    assert_eq!(result, 0, "nobody signalled {handle:#x}");
}
/// Reads, lets others go first, and writes. Wrong at once if the lock around it does not hold.
fn slow_add(g: &Game, at: u64) {
    let old = word(at);
    g.call("Sleep", &[0]);
    look();
    put(at, old + 1);
}
fn thread(g: &Game, name: &'static str, call: hn_abi::GuestFn, argument: u64) -> u64 {
    let args = [0, 0x2_0000, address(name, call), argument, 0, 0];
    let handle = g.call("CreateThread", &args);
    assert_ne!(handle, 0, "error {}", g.error());
    handle
}

/// A short life. Every other one ends in the middle, on a fiber.
unsafe extern "C-unwind" fn child(ctx: *mut GuestCtx) {
    unsafe extern "C-unwind" fn last_fiber(ctx: *mut GuestCtx) {
        // SAFETY: a game function's own registers.
        Game(ctx).call("ExitThread", &[unsafe { (*ctx).rcx }]);
    }
    assert!(counts_as_intel() && has_signal_stack());
    // SAFETY: as above.
    let shared = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    g.call("AcquireSRWLockExclusive", &[shared + SLIM]);
    slow_add(&g, shared + BY_CHILDREN);
    let odd = word(shared + BY_CHILDREN) % 2 == 1;
    g.call("ReleaseSRWLockExclusive", &[shared + SLIM]);
    if odd {
        g.call("ConvertThreadToFiber", &[0]);
        let fiber = g.call("CreateFiber", &[0, address("last_fiber", last_fiber), 3]);
        g.call("SwitchToFiber", &[fiber]);
    }
    // SAFETY: as above.
    unsafe { finish(ctx, 0u32) }
}

/// Argument: the fiber to go back to, a counter, and a value of its own thread.
unsafe extern "C-unwind" fn counts(ctx: *mut GuestCtx) {
    // SAFETY: a game function's own registers.
    let list = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    loop {
        assert!(counts_as_intel());
        // SAFETY: as above. `gs:[20h]` is this fiber, whose first word is its argument.
        assert_eq!(word(word(unsafe { (*ctx).gs_base } + 0x20)), list);
        put(list + 8, word(list + 8) + 1);
        g.call("SwitchToFiber", &[word(list)]);
    }
}
fn fibers(g: &Game) {
    let main = g.call("ConvertThreadToFiber", &[0]);
    let list = g.call("calloc", &[2, 8]);
    put(list, main);
    let two = [0; 2].map(|_| g.call("CreateFiber", &[0, address("counts", counts), list]));
    for _ in 0..3 {
        for fiber in two {
            g.call("SwitchToFiber", &[fiber]);
            look();
        }
    }
    assert_eq!(word(list + 8), 6);
    SWITCHES.fetch_add(12, Relaxed);
    for fiber in two {
        g.call("DeleteFiber", &[fiber]);
    }
    g.call("free", &[list]);
    assert_eq!(g.call("ConvertFiberToThread", &[]), 1);
}

/// Room for one piece, in 8-byte words, and how many pieces there are.
const PIECE: u64 = 512;
const PIECES: u64 = 4;
/// Works as the engines' unpackers do: on a fiber, without the turn, and back to the other fiber from the middle of it for
/// every piece. Argument: the fiber to go back to, what to begin with, and the room.
unsafe extern "C-unwind" fn unpacks(ctx: *mut GuestCtx) {
    // SAFETY: a game function's own registers.
    let list = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    hn_turn::outside(&mut || {
        for _ in 0..PIECES {
            let first = word(list + 8);
            for n in 0..PIECE {
                put(list + 16 + 8 * n, first.wrapping_mul(n + 1));
                look();
            }
            g.call("SwitchToFiber", &[word(list)]);
            assert!(counts_as_intel());
        }
    });
    g.call("SwitchToFiber", &[word(list)]);
}
fn unpacked(g: &Game, mark: u64) {
    let main = g.call("ConvertThreadToFiber", &[0]);
    let list = g.call("calloc", &[2 + PIECE, 8]);
    put(list, main);
    let fiber = g.call("CreateFiber", &[0, address("unpacks", unpacks), list]);
    for piece in 0..PIECES {
        put(list + 8, mark + piece);
        g.call("SwitchToFiber", &[fiber]);
        look();
        assert!((0..PIECE).all(|n| word(list + 16 + 8 * n) == (mark + piece).wrapping_mul(n + 1)));
    }
    g.call("SwitchToFiber", &[fiber]);
    SWITCHES.fetch_add(2 * PIECES + 2, Relaxed);
    g.call("DeleteFiber", &[fiber]);
    g.call("free", &[list]);
    assert_eq!(g.call("ConvertFiberToThread", &[]), 1);
}

/// Writes a file, reads it back and compares. In the mapped folder and in the player's own.
fn file(g: &Game, path: u64, data: u64, back: u64, mark: u64) {
    for at in (0..FILE).step_by(8) {
        put(data + at, mark.wrapping_mul(at + 1));
    }
    let count = back + FILE;
    const READ_AND_WRITE: u64 = 0xC000_0000;
    let file = g.call("CreateFileA", &[path, READ_AND_WRITE, 0, 0, 2, 0, 0]);
    assert_ne!(file, u64::MAX, "error {}", g.error());
    assert_eq!(g.call("WriteFile", &[file, data, FILE, count, 0]), 1);
    assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 0]), 0);
    assert_eq!(g.call("ReadFile", &[file, back, FILE, count, 0]), 1);
    assert_eq!(word(count) & 0xffff_ffff, FILE);
    assert_eq!(g.call("memcmp", &[data, back, FILE]) as u32, 0);
    assert_eq!(g.call("CloseHandle", &[file]), 1);
    assert_eq!(g.call("DeleteFileA", &[path]), 1);
}

unsafe extern "C-unwind" fn worker(ctx: *mut GuestCtx) {
    // SAFETY: a game function's own registers.
    let shared = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    let me = word(shared + NEXT);
    put(shared + NEXT, me + 1);
    let id = g.call("GetCurrentThreadId", &[]);
    g.call("TlsSetValue", &[word(shared + SLOT), id]);
    let paths = ["C:\\Couch\\stress", "C:\\Users\\Player\\stress"]
        .map(|start| g.text(&format!("{start}-{me}.bin")));
    let (data, back) = (g.call("malloc", &[FILE]), g.call("malloc", &[FILE + 8]));
    let event = |n: u64| word(shared + EVENTS + 8 * (n % WORKERS));
    loop {
        // One token goes round. Whoever has it passes it on, so all four make the same number of rounds.
        wait(&g, event(me));
        if me == 0 && g.call("GetTickCount", &[]) >= word(shared + UNTIL) {
            put(shared + STOP, 1);
        }
        let stop = word(shared + STOP) != 0;
        g.call("SetEvent", &[event(me + 1)]);
        if stop {
            break;
        }
        let round = ROUNDS.fetch_add(1, Relaxed);
        if RACE.load(Relaxed) {
            // As `hn_turn::outside` for code that is not alone with its memory.
            TURNS.leave();
            // Spread over a millisecond, so that others are in here at the same time.
            for _ in 0..10 {
                put(shared + RACED, word(shared + RACED) + 1);
                std::thread::sleep(Duration::from_micros(100));
            }
            TURNS.enter();
        }
        file(&g, paths[(round % 2) as usize], data, back, round + 1);

        let children = [0; 2].map(|_| thread(&g, "child", child, shared));
        wait(&g, word(shared + SEMAPHORE));
        g.call("EnterCriticalSection", &[shared + SECTION]);
        slow_add(&g, shared + BY_SECTION);
        g.call("LeaveCriticalSection", &[shared + SECTION]);
        g.call("ReleaseSemaphore", &[word(shared + SEMAPHORE), 1, 0]);
        fibers(&g);
        unpacked(&g, round + 1);
        g.call("AcquireSRWLockExclusive", &[shared + SLIM]);
        slow_add(&g, shared + BY_SLIM);
        g.call("ReleaseSRWLockExclusive", &[shared + SLIM]);
        for child in children {
            wait(&g, child);
            assert_eq!(g.call("CloseHandle", &[child]), 1);
            CHILDREN.fetch_add(1, Relaxed);
        }
        assert_eq!(g.call("TlsGetValue", &[word(shared + SLOT)]), id);
        assert!(counts_as_intel() && has_signal_stack());
    }
    for block in [paths[0], paths[1], data, back] {
        g.call("free", &[block]);
    }
    // SAFETY: as above.
    unsafe { finish(ctx, 0u32) }
}

/// Ends the program if the four make no round for this long. It knows nothing of turns.
fn watchdog() {
    const STUCK: Duration = Duration::from_secs(10);
    let (mut last, mut since) = (0, Instant::now());
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let now = ROUNDS.load(Relaxed);
        if now != last {
            (last, since) = (now, Instant::now());
        } else if since.elapsed() > STUCK {
            eprintln!("HANG: no round for {STUCK:?}, after {now}");
            exit(1);
        }
    }
}

fn main() {
    let Some(seconds) = std::env::args().nth(1).and_then(|s| s.parse::<u64>().ok()) else {
        eprintln!("usage: stress SECONDS [race]");
        exit(2);
    };
    RACE.store(
        std::env::args().nth(2).is_some_and(|a| a == "race"),
        Relaxed,
    );
    std::thread::spawn(watchdog);
    let mut right = false;
    game(|g| {
        let shared = g.call("calloc", &[32, 8]);
        g.call("InitializeSRWLock", &[shared + SLIM]);
        g.call("InitializeCriticalSection", &[shared + SECTION]);
        put(
            shared + SEMAPHORE,
            g.call("CreateSemaphoreA", &[0, 2, 2, 0]),
        );
        put(shared + SLOT, g.call("TlsAlloc", &[]));
        let until = g.call("GetTickCount", &[]) + 1000 * seconds;
        put(shared + UNTIL, until);
        for n in 0..WORKERS {
            // The first one has the token.
            let event = g.call("CreateEventA", &[0, 0, u64::from(n == 0), 0]);
            put(shared + EVENTS + 8 * n, event);
        }
        for n in 0..WORKERS {
            put(
                shared + HANDLES + 8 * n,
                thread(g, "worker", worker, shared),
            );
        }
        let limit = 1000 * seconds + PATIENCE;
        let all = [WORKERS, shared + HANDLES, 1, limit];
        assert_eq!(g.call("WaitForMultipleObjects", &all), 0, "not all ended");
        let rounds = ROUNDS.load(Relaxed);
        let children = CHILDREN.load(Relaxed);
        let counted = [BY_SLIM, BY_SECTION, BY_CHILDREN].map(|at| word(shared + at));
        right = rounds > 0 && counted == [rounds, rounds, children] && children == 2 * rounds;
        println!(
            "{seconds} s, {WORKERS} threads: {rounds} rounds, {rounds} files, {children} short threads, {} fiber \
             switches; counted under the locks {counted:?}: {}",
            SWITCHES.load(Relaxed),
            if right { "right" } else { "WRONG" }
        );
    });
    game::remove_folders();
    exit(i32::from(!right));
}
