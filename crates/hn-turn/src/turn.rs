//! Who runs game code. At most one thread does, and handing over orders everything before it ahead of everything after
//! it, so plain Arm loads and stores inside are as good as Intel's: only one thread ever makes them.
//!
//! * **A turn lasts [`TURN`] while others wait.** Then a waiter sets `solo_wanted`, which converted code looks at in every
//!   loop and at every function entry. With shorter turns two busy threads would do little but hand over.
//! * **A look is not a turn.** A thread in a wait loop hands over at once ([`yield_now`]) and asks to look again after
//!   10 µs, then 20, 40, 80 and 100. All waiting threads look one after the other, in one go.
//! * **Order:** who has waited [`AGED`] goes first; then higher Windows priority, then first come. A thread that has just
//!   looked, with nobody having worked since, comes after all others: it would see the same.
//! * **Waking takes 5 µs, handing over to a thread that is awake 0.3.** So whoever is next is awake shortly before, and
//!   macOS's timers, which ring about a quarter too late, are set that much earlier.
//!
//! **One word per waiter.** The thread that leaves writes `GO` with a single exchange, and that is the last time it looks
//! at the other thread's record: from there on the other one runs, may end, and frees it. Records are never reused.
use crate::os::{self, Locked, SignalStack, breathe, now, sleep_on, wake};
use hn_abi::loud_stop;
use std::{
    cell::Cell,
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::*},
    },
};

/// How long a turn lasts while others wait, in nanoseconds.
pub const TURN: u64 = 100_000;
/// After this long a waiter goes first, whatever its priority.
pub const AGED: u64 = 1_000_000;
/// The first pause between two looks of a wait loop. Doubles up to [`TURN`].
const LOOK_AGAIN: u64 = 10_000;
/// A yield this soon after the last one means that the loop only looked.
const ONLY_LOOKED: u64 = 3_000;
/// Whoever is next is awake this long before its time.
const AHEAD: u64 = 12_000;
/// How long it stays awake after its time.
const LINGER: u64 = 20_000;
/// So long after its time, any waiter that is awake asks. The first one that is not next wakes up for it: now and then
/// macOS wakes a thread milliseconds too late, but rarely two.
const OVERDUE: u64 = 30_000;
/// Everybody else sleeps this long, unless woken.
const LONG: u64 = 1_000_000;

/// What a waiter does meanwhile: be awake in time and ask; ask if nobody has; or sleep until it is woken.
const NEXT: u32 = 0;
const SPARE: u32 = 1;
const LATER: u32 = 2;

const WAITING: u32 = 0;
const ASLEEP: u32 = 1;
/// Somebody has woken it, but it does not run yet.
const WOKEN: u32 = 2;
const GO: u32 = 3;

/// A word that converted code reads all the time. Alone on its cache lines.
#[repr(C, align(128))]
pub struct Word(pub AtomicU32);

/// Not 0: the thread inside should hand over (`solo_give_way`).
#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static solo_wanted: Word = Word(AtomicU32::new(0));
/// Not 0: somebody waits, whether or not the turn has lasted long enough. For wait loops (`solo_wait_again`).
#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static solo_waiting: Word = Word(AtomicU32::new(0));

/// When the thread that is next may ask for the turn.
static ASK_AT: AtomicU64 = AtomicU64::new(0);
/// Until then the thread inside is probably only looking, so whoever is next stays awake.
static STAY_AWAKE: AtomicU64 = AtomicU64::new(0);

/// A thread's record. Only its own thread uses the `Cell`s. The atomics belong to whoever holds the queue's lock too, but
/// only while the record is in the queue; and to the thread that hands over, for its one exchange.
#[repr(align(128))]
pub struct Me {
    /// `WAITING`, `ASLEEP`, `WOKEN` or `GO`.
    state: AtomicU32,
    /// [`NEXT`], [`SPARE`] or [`LATER`].
    part: AtomicU32,
    /// When it will wake by itself.
    until: AtomicU64,
    /// Shared with `thread::Entry` so the queue never locks `thread::TABLE`.
    priority: Arc<AtomicI32>,
    pub id: u32,
    holds: Cell<bool>,
    /// In [`outside`].
    outside: Cell<bool>,
    last_look: Cell<u64>,
    looks: Cell<u32>,
}

/// What the queue knows about a waiter.
struct Waiting {
    me: *const Me,
    since: u64,
    priority: i32,
    /// How long the thread inside is left alone.
    patience: u64,
    /// In a wait loop: it will hand over again at once.
    looks: bool,
    /// The number of working turns when it last looked.
    looked_after: Option<u64>,
}
// SAFETY: the pointer is only used as `Me` allows.
unsafe impl Send for Waiting {}

struct Queue {
    /// Somebody has the turn. When nobody has, nobody waits: leaving passes the turn straight on.
    inside: bool,
    began: u64,
    /// Turns that did more than look.
    worked: u64,
    /// First come first.
    line: Vec<Waiting>,
}
static QUEUE: Locked<Queue> = Locked::new(Queue {
    inside: false,
    began: 0,
    worked: 0,
    line: Vec::new(),
});

/// Threads to wake once the lock is open: addresses only, because the threads may be gone by then.
#[derive(Default)]
struct Wake {
    who: [Option<*mut u32>; 8],
}
impl Wake {
    fn has_room(&self) -> bool {
        self.who.iter().any(Option::is_none)
    }
    fn add(&mut self, address: *mut u32) {
        if let Some(free) = self.who.iter_mut().find(|w| w.is_none()) {
            *free = Some(address);
        }
    }
    fn go(self) {
        self.who.into_iter().flatten().for_each(wake);
    }
}

impl Queue {
    /// Who is next, as a place in the line. `at_once`: the turn is free now, so it matters who is awake. A plan for later
    /// leaves that out, or nobody would wake a looking thread in time.
    fn next(&self, now: u64, at_once: bool) -> Option<usize> {
        let first = self.line.first()?;
        if now.saturating_sub(first.since) >= AGED {
            return Some(0);
        }
        let rank = |w: &Waiting| match w.looked_after {
            Some(n) if n == self.worked => 2,
            // Waking up takes 5 to 20 µs, and the turn would stand still meanwhile. It looks next time.
            // SAFETY: a record in the queue is alive.
            _ if at_once && w.looks && unsafe { (*w.me).state.load(Relaxed) } != WAITING => 1,
            _ => 0,
        };
        // `min_by_key` keeps the first of equals: first come, first served.
        let best = |(_, w): &(usize, &Waiting)| (rank(w), std::cmp::Reverse(w.priority));
        self.line.iter().enumerate().min_by_key(best).map(|x| x.0)
    }

    /// Decides when the thread inside is asked to go, and who has to be awake then. Called after every change.
    fn plan(&self, now: u64, wakes: &mut Wake) {
        let Some(next) = self.next(now, false).and_then(|i| self.line.get(i)) else {
            solo_waiting.0.store(0, Relaxed);
            return;
        };
        solo_waiting.0.store(1, Relaxed);
        let patience = if next.looks {
            let all = self.line.iter().filter(|w| w.looks);
            all.map(|w| w.patience).min().unwrap_or(TURN)
        } else {
            next.patience
        };
        let ask_at = self.began + patience;
        ASK_AT.store(ask_at, Relaxed);
        let at_once = now < STAY_AWAKE.load(Relaxed);
        // The next one, and if that only looks, the other looking ones and the first that will work.
        let (mut worker, mut spare) = (false, false);
        for w in &self.line {
            let soon = std::ptr::eq(w.me, next.me)
                || next.looks && (w.looks || !std::mem::replace(&mut worker, true));
            // SAFETY: the record is in the queue, so its thread waits and cannot be let go while we hold the lock.
            let me = unsafe { &*w.me };
            let part = match soon {
                true => NEXT,
                false if !std::mem::replace(&mut spare, true) => SPARE,
                false => LATER,
            };
            me.part.store(part, Relaxed);
            if soon
                && (at_once && !w.looks || me.until.load(Relaxed) > ask_at)
                && wakes.has_room()
                // One step, because it may be waking up by itself right now.
                && me
                    .state
                    .compare_exchange(ASLEEP, WOKEN, AcqRel, Relaxed)
                    .is_ok()
            {
                wakes.add(me.state.as_ptr());
            }
        }
    }
}

/// Timers ring about 28% late.
fn early(nap: u64) -> u64 {
    nap * 25 / 32
}

/// Waits until the turn is ours. The record is in the queue.
fn wait(me: &Me) {
    let gone = || me.state.load(Acquire) == GO;
    loop {
        if gone() {
            return;
        }
        let t = now();
        let ask_at = ASK_AT.load(Relaxed);
        let part = me.part.load(Relaxed);
        let nap = if part == LATER && t < ask_at + OVERDUE {
            LONG
        } else if part == SPARE && t < ask_at + OVERDUE {
            early(ask_at + OVERDUE - t)
        } else if t < STAY_AWAKE.load(Relaxed) {
            breathe();
            continue;
        } else if t + 2 * AHEAD < ask_at {
            early(ask_at - t - AHEAD)
        } else {
            // Nearly there: stay awake, and ask when it is time.
            while now() < ask_at {
                if gone() {
                    return;
                }
                breathe();
            }
            // The plan may have changed meanwhile.
            if ASK_AT.load(Relaxed) != ask_at {
                continue;
            }
            if solo_wanted.0.load(Relaxed) == 0 {
                solo_wanted.0.store(1, Relaxed);
            }
            let end = now() + LINGER;
            while now() < end {
                if gone() {
                    return;
                }
                breathe();
            }
            if ASK_AT.load(Relaxed) != ask_at {
                continue;
            }
            TURN
        };
        me.until.store(now() + nap, Relaxed);
        if me
            .state
            .compare_exchange(WAITING, ASLEEP, AcqRel, Acquire)
            .is_err()
        {
            continue; // GO, most likely. Only the look at the top of this loop may decide that.
        }
        sleep_on(&me.state, ASLEEP, Some(nap));
        // Awake again, by itself or woken; unless we have the turn.
        let _ = me
            .state
            .try_update(AcqRel, Acquire, |s| (s != GO).then_some(WAITING));
    }
}

/// How a thread that hands over wants the turn back.
struct Again {
    patience: u64,
    looks: bool,
}

/// Gives the turn to whoever is next. True if the turn is still ours, because nobody waits.
fn pass_on(me: &Me, worked: bool, again: Option<Again>) -> bool {
    let mut wakes = Wake::default();
    let next = QUEUE.with(|q| {
        let t = now();
        q.worked += u64::from(worked);
        let next = q.next(t, true).map(|i| q.line.remove(i));
        solo_wanted.0.store(0, Relaxed);
        q.began = t;
        match (&next, &again) {
            (None, None) => q.inside = false,
            (Some(_), Some(a)) => {
                me.state.store(WAITING, Relaxed);
                q.line.push(Waiting {
                    me,
                    since: t,
                    priority: me.priority.load(Relaxed),
                    patience: a.patience,
                    looks: a.looks,
                    looked_after: a.looks.then_some(q.worked),
                });
            }
            _ => {}
        }
        let looks = next.as_ref().is_some_and(|n| n.looks);
        STAY_AWAKE.store(if looks { t + LINGER } else { 0 }, Relaxed);
        q.plan(t, &mut wakes);
        next.map(|n| n.me)
    });
    let Some(next) = next else {
        return again.is_some();
    };
    me.holds.set(false);
    // SAFETY: we took the record out of the queue, so its thread waits for exactly this write and is alive until it.
    let state = unsafe { &(*next).state };
    let address = state.as_ptr();
    // The last use of the record. Release: all we did is seen by the next thread.
    let was = state.swap(GO, AcqRel);
    #[cfg(feature = "trial")]
    let was = crate::trial::after_exchange(was, address, ASLEEP);
    if was == ASLEEP || was == WOKEN {
        wake(address);
    }
    wakes.go();
    false
}

fn enter_with(me: &Me, again: Again) {
    let mut wakes = Wake::default();
    let free = QUEUE.with(|q| {
        let t = now();
        if !q.inside {
            q.inside = true;
            q.began = t;
            return true;
        }
        me.state.store(WAITING, Relaxed);
        q.line.push(Waiting {
            me,
            since: t,
            priority: me.priority.load(Relaxed),
            patience: again.patience,
            looks: again.looks,
            looked_after: None,
        });
        q.plan(t, &mut wakes);
        false
    });
    wakes.go();
    if !free {
        wait(me);
    }
    me.holds.set(true);
}

/// While a match loads: how long the thread inside is left alone by one that comes back with work.
const HURRY: u64 = 2_000;

/// While a match loads, one thread shows the loading page again and again, and the others read and unpack. Each of those
/// comes back many thousand times and waited 100 µs for the page each time: up to half of all loading.
fn patience_now(patience: u64, loads: bool) -> u64 {
    // A shorter patience than a turn is a looking thread's own.
    if loads && patience >= TURN {
        HURRY
    } else {
        patience
    }
}

/// Waits for the turn, and leaves the thread inside alone until its turn has lasted `patience` nanoseconds.
pub fn enter_after(patience: u64) {
    let me = me();
    if me.holds.get() {
        loud_stop("hn-turn: a thread asked for the turn it already has");
    }
    let looks = patience < TURN;
    let patience = patience_now(patience, hn_abi::loading::now());
    enter_with(me, Again { patience, looks });
}

pub fn leave() {
    let me = me();
    if !me.holds.replace(false) {
        loud_stop("hn-turn: a thread gave up a turn it does not have");
    }
    pass_on(me, true, None);
}

/// Runs converted code without the turn, beside whoever has it.
///
/// Only for code that nobody could tell the difference for: it asks for no lock, uses no atomic instruction, calls through no
/// address, writes to no variable of the image, and of Windows calls only what `checks/off-turn.py` allows. On Windows such
/// code runs beside all other threads as well, so what it reads and writes is its own until it is done; giving the turn up
/// and taking it back puts all of that in order.
///
/// The loops of converted code still ask whether to hand the turn over. Out here that does nothing.
pub fn outside(work: &mut dyn FnMut()) {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            come_back();
        }
    }
    go_outside();
    let _back = Back;
    work();
}

/// Out of line, as [`come_back`] and [`is_outside`]: a fiber may be on another thread after a switch, and must not go on with
/// the record of the one before.
#[inline(never)]
pub fn go_outside() {
    leave();
    me().outside.set(true);
}
#[inline(never)]
pub fn come_back() {
    if !me().outside.replace(false) {
        loud_stop("hn-turn: a thread came back that was not outside");
    }
    enter_after(TURN);
}
#[inline(never)]
pub fn is_outside() -> bool {
    me().outside.get()
}

/// The turn has lasted long enough: hands over and waits for the next one.
pub fn swap() {
    #[cfg(feature = "trial")]
    crate::trial::inside();
    let me = me();
    if me.outside.get() {
        return;
    }
    if !me.holds.get() {
        loud_stop("hn-turn: a thread gave way without having the turn");
    }
    let again = Again {
        patience: TURN,
        looks: false,
    };
    if !pass_on(me, true, Some(again)) {
        wait(me);
        me.holds.set(true);
    }
}

/// For a thread that cannot go on until another one has done something: wait loops, `SwitchToThread`, `Sleep(0)`.
pub fn yield_now() {
    #[cfg(feature = "trial")]
    crate::trial::inside();
    if solo_waiting.0.load(Relaxed) == 0 {
        return;
    }
    let me = me();
    if me.outside.get() {
        return;
    }
    if !me.holds.get() {
        loud_stop("hn-turn: a thread gave way without having the turn");
    }
    let only_looked = now().saturating_sub(me.last_look.get()) < ONLY_LOOKED;
    let looks = if only_looked { me.looks.get() + 1 } else { 0 };
    me.looks.set(looks);
    let again = Again {
        patience: (LOOK_AGAIN << looks.min(4)).min(TURN),
        looks: true,
    };
    if !pass_on(me, !only_looked, Some(again)) {
        wait(me);
        me.holds.set(true);
    }
    me.last_look.set(now());
}

#[inline]
pub fn holds_turn() -> bool {
    // SAFETY: the record of the current thread, or null.
    unsafe { ME.get().as_ref() }.is_some_and(|me| me.holds.get())
}

/// The number changed while the thread may be waiting.
pub fn new_priority(id: u32, priority: i32) {
    let mut wakes = Wake::default();
    QUEUE.with(|q| {
        // SAFETY: a record in the queue is alive.
        let its = q.line.iter_mut().find(|w| unsafe { (*w.me).id } == id);
        if let Some(w) = its {
            w.priority = priority;
            q.plan(now(), &mut wakes);
        }
    });
    wakes.go();
}

thread_local! {
    static ME: Cell<*const Me> = const { Cell::new(null()) };
    static LEAVING: Cell<Option<Guest>> = const { Cell::new(None) };
}

/// What a thread that hn-turn did not start needs at its end.
struct Guest {
    _signals: SignalStack,
}
impl Drop for Guest {
    fn drop(&mut self) {
        let id = me().id;
        forget_me();
        crate::thread::ended(id, 0);
    }
}

/// The current thread's record. A thread that comes here for the first time is checked, and gets one.
pub fn me() -> &'static Me {
    let me = ME.get();
    if me.is_null() {
        return newcomer();
    }
    // SAFETY: freed only by `forget_me`, at the end of this same thread. Nobody keeps the reference that long.
    unsafe { &*me }
}

#[cold]
fn newcomer() -> &'static Me {
    let me = begin(crate::thread::register());
    LEAVING.set(Some(Guest {
        _signals: SignalStack::install(),
    }));
    me
}

/// True when the current thread has a record already.
pub fn is_known() -> bool {
    !ME.get().is_null()
}

/// Makes the current thread's record, a memory block of its own. From here on the thread also counts as Intel does with
/// NaNs, whoever started it, because converted code may run on it.
pub fn begin(id: u32) -> &'static Me {
    if !os::has_turn_class() {
        loud_stop(
            "hn-turn: a thread asked for the turn without macOS class USER_INTERACTIVE (adopt_thread gives it)",
        );
    }
    os::use_intel_floats();
    #[cfg(feature = "trial")]
    crate::trial::saw_class();
    let me = Box::into_raw(Box::new(Me {
        state: AtomicU32::new(WAITING),
        part: AtomicU32::new(LATER),
        until: AtomicU64::new(0),
        priority: crate::thread::shared_priority(id),
        id,
        holds: Cell::new(false),
        outside: Cell::new(false),
        last_look: Cell::new(0),
        looks: Cell::new(0),
    }));
    ME.set(me);
    // SAFETY: just made.
    unsafe { &*me }
}

/// Frees the current thread's record.
pub fn forget_me() {
    let me = ME.replace(null());
    // SAFETY: made by `begin` on this thread, and out of use: not in the queue, because this thread is running.
    let me = unsafe { Box::from_raw(me.cast_mut()) };
    if me.holds.get() {
        loud_stop("hn-turn: a thread ended with the turn in its hands");
    }
}
