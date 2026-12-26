//! Windows' slim reader/writer locks. The whole lock is the game's own 8-byte word, written as Windows does: bit 0 for
//! "locked", and from bit 4 up how many read. 0 is a free lock, which is also how the game makes one.
//!
//! Whoever touches a lock holds the turn, so plain reads and writes are enough.
use crate::setup;
use hn_abi::{HostFunction, TurnScheduler, host_fn, host_table, loud_stop};
use hn_turn::Event;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const LOCKED: u64 = 1;
const READER: u64 = 16;

/// Some lock was given back while somebody waited for one.
static FREED: Event = Event::new();
/// Threads that wait. Only changed with the turn.
static WAITING: AtomicU32 = AtomicU32::new(0);

/// Readers may join readers, also while a writer waits: a thread that reads twice then never blocks itself.
fn try_lock(lock: *mut u64, write: bool) -> bool {
    // SAFETY: the game's lock, and this thread has the turn.
    unsafe {
        let free = match (lock.read(), write) {
            (0, _) => true,
            (word, false) => word >= READER,
            (_, true) => false,
        };
        if free {
            lock.write((lock.read() | LOCKED) + if write { 0 } else { READER });
        }
        free
    }
}

fn wait_and_lock(lock: *mut u64, write: bool) {
    let turns = setup().turns;
    while !try_lock(lock, write) {
        // Giving a lock back takes the turn, so from here on none is missed.
        let seen = FREED.seen();
        WAITING.fetch_add(1, Relaxed);
        turns.leave();
        FREED.wait(seen, None);
        turns.enter();
        WAITING.fetch_sub(1, Relaxed);
    }
}

fn give_back(lock: *mut u64, write: bool) {
    // SAFETY: as in `try_lock`.
    unsafe {
        let word = lock.read();
        let left = match write {
            true if word == LOCKED => 0,
            false if word >= LOCKED + READER => word - READER,
            _ => loud_stop(&format!(
                "an SRW lock is given back that is not held (word {word:#x})"
            )),
        };
        lock.write(if left == LOCKED { 0 } else { left });
        if (left == LOCKED || left == 0) && WAITING.load(Relaxed) != 0 {
            FREED.happened();
        }
    }
}

host_fn! {
    fn InitializeSRWLock(lock: *mut u64) {
        // SAFETY: the game's own lock, not yet in use.
        unsafe { lock.write(0) };
    }
}
host_fn! { fn AcquireSRWLockExclusive(lock: *mut u64) { wait_and_lock(lock, true) } }
host_fn! { fn AcquireSRWLockShared(lock: *mut u64) { wait_and_lock(lock, false) } }
host_fn! { fn TryAcquireSRWLockExclusive(lock: *mut u64) -> u8 { try_lock(lock, true).into() } }
host_fn! { fn TryAcquireSRWLockShared(lock: *mut u64) -> u8 { try_lock(lock, false).into() } }
host_fn! { fn ReleaseSRWLockExclusive(lock: *mut u64) { give_back(lock, true) } }
host_fn! { fn ReleaseSRWLockShared(lock: *mut u64) { give_back(lock, false) } }

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": InitializeSRWLock, AcquireSRWLockExclusive, AcquireSRWLockShared, TryAcquireSRWLockExclusive,
        TryAcquireSRWLockShared, ReleaseSRWLockExclusive, ReleaseSRWLockShared
};
