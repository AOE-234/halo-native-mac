//! Recursive Windows critical sections. As with SRW locks, only the turn owner
//! touches guest fields. A waiting thread retains its event across the whole wait.
use crate::{glue, setup};
use hn_abi::{HostFunction, TurnScheduler, host_fn, host_table};
use hn_turn::Event;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

#[repr(C)]
#[derive(Default)]
struct Section {
    debug: u64,
    count: i32,
    recursion: i32,
    owner: u64,
    semaphore: u64,
    spin: u64,
}
const _: () = assert!(size_of::<Section>() == 40);

type Queue = VecDeque<Arc<Event>>;
static WAITERS: Mutex<BTreeMap<usize, Queue>> = Mutex::new(BTreeMap::new());
// A bucket hit only prompts a lookup. Wakeups always use the full address.
// Even with a busy lock, unrelated uncontended releases normally need just a load.
static WAITING: [AtomicU32; 1024] = [const { AtomicU32::new(0) }; 1024];
fn bucket(at: usize) -> &'static AtomicU32 {
    &WAITING[((at >> 3) ^ (at >> 13)) & (WAITING.len() - 1)]
}

fn register(at: usize, event: Arc<Event>) {
    WAITERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(at)
        .or_default()
        .push_back(event);
    bucket(at).fetch_add(1, Relaxed);
}

fn wake_one(at: usize) {
    // All registration and release happens under the turn. This is the only
    // atomic operation needed on the uncontended path.
    if bucket(at).load(Relaxed) == 0 {
        return;
    }
    let mut waiting = WAITERS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(q) = waiting.get_mut(&at) else {
        return;
    };
    let wake = q.pop_front();
    if q.is_empty() {
        waiting.remove(&at);
    }
    drop(waiting);
    if let Some(event) = wake {
        bucket(at).fetch_sub(1, Relaxed);
        event.happened();
    }
}

pub unsafe fn k32_cs_init(lock: *mut u8, spin: u32) {
    unsafe {
        lock.cast::<Section>().write(Section {
            debug: u64::MAX,
            count: -1,
            spin: u64::from(spin & 0xffffff),
            ..Section::default()
        })
    }
}
unsafe fn try_enter(lock: *mut u8) -> bool {
    let tid = u64::from(unsafe { glue::k32_current_tid() });
    let cs = unsafe { &mut *lock.cast::<Section>() };
    if cs.recursion > 0 && cs.owner != tid {
        return false;
    }
    cs.recursion = cs.recursion.saturating_add(1);
    cs.owner = tid;
    cs.count = -2;
    true
}
pub unsafe fn k32_cs_enter(lock: *mut u8) {
    while !unsafe { try_enter(lock) } {
        let event = Arc::new(Event::new());
        let seen = event.seen();
        register(lock as usize, event.clone());
        let turns = setup().turns;
        turns.leave();
        while event.seen() == seen {
            event.wait(seen, None);
        }
        turns.enter();
    }
}
pub unsafe fn k32_cs_leave(lock: *mut u8) {
    let cs = unsafe { &mut *lock.cast::<Section>() };
    if cs.recursion > 1 {
        cs.recursion -= 1;
        return;
    }
    cs.recursion = 0;
    cs.count = -1;
    cs.owner = 0;
    wake_one(lock as usize);
}

host_fn! {
    fn InitializeCriticalSection(lock: *mut u8) {
        unsafe { k32_cs_init(lock, 0) }
    }
}
host_fn! {
    fn InitializeCriticalSectionAndSpinCount(lock: *mut u8, spin: u32) -> u32 {
        unsafe { k32_cs_init(lock, spin) };
        1
    }
}
host_fn! {
    fn DeleteCriticalSection(lock: *mut u8) {
        unsafe { lock.cast::<Section>().write(Section::default()) }
    }
}
host_fn! {
    fn EnterCriticalSection(lock: *mut u8) {
        unsafe { k32_cs_enter(lock) }
    }
}
host_fn! {
    fn TryEnterCriticalSection(lock: *mut u8) -> u32 {
        u32::from(unsafe { try_enter(lock) })
    }
}
host_fn! {
    fn LeaveCriticalSection(lock: *mut u8) {
        unsafe { k32_cs_leave(lock) }
    }
}

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll":InitializeCriticalSection,InitializeCriticalSectionAndSpinCount,DeleteCriticalSection,
        EnterCriticalSection,TryEnterCriticalSection,LeaveCriticalSection
};

#[test]
fn a_release_wakes_just_one_waiter_on_that_address() {
    let [first, next, other] = std::array::from_fn(|_| Arc::new(Event::new()));
    register(1, first.clone());
    register(1, next.clone());
    // 1 and 2 deliberately collide in the same bucket.
    register(2, other.clone());
    wake_one(1);
    assert_eq!((first.seen(), next.seen(), other.seen()), (1, 0, 0));
    wake_one(2);
    assert_eq!((next.seen(), other.seen()), (0, 1));
    wake_one(1);
    assert_eq!(next.seen(), 1);
}
