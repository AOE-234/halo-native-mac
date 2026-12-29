//! The few things hn-turn asks of macOS, each behind a small safe function.
use hn_abi::loud_stop;
use libc::{c_int, c_void, qos_class_t};
use std::{
    cell::UnsafeCell,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::*},
};

/// The one macOS class every thread that takes turns has. macOS does not lift the thread that holds the turn, so a
/// lower one could be pushed aside while all the others wait for it.
pub const CLASS: qos_class_t = qos_class_t::QOS_CLASS_USER_INTERACTIVE;

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
    fn qos_class_self() -> u32;
    fn thread_policy_get(
        thread: libc::mach_port_t,
        policy: u32,
        info: *mut u32,
        count: *mut u32,
        get_default: *mut c_int,
    ) -> c_int;
}

/// Nanoseconds that never jump.
#[inline]
pub fn now() -> u64 {
    // SAFETY: no conditions.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}

/// A short rest inside a waiting loop.
#[inline]
pub fn breathe() {
    // SAFETY: only makes the processor wait for its own earlier instructions.
    unsafe { core::arch::asm!("isb", options(nostack, nomem, preserves_flags)) }
}

/// The class for turns, or the one above it.
pub fn has_turn_class() -> bool {
    // SAFETY: no conditions.
    unsafe { qos_class_self() == CLASS as u32 || is_real_time() }
}

/// True for a thread that asked macOS for the class of sound threads, as hn-audio's mixer does. macOS runs it before all
/// others, so it is as good for turns, and nothing here may take that class away again.
pub fn is_real_time() -> bool {
    const TIME_CONSTRAINT: u32 = 2;
    let mut policy = [0u32; 4];
    let (mut count, mut only_the_default) = (4, 0);
    // SAFETY: only asks, with room for the four numbers of this policy.
    let result = unsafe {
        thread_policy_get(
            libc::pthread_mach_thread_np(libc::pthread_self()),
            TIME_CONSTRAINT,
            policy.as_mut_ptr(),
            &mut count,
            &mut only_the_default,
        )
    };
    result == 0 && only_the_default == 0
}

/// Gives the current thread the class for turns.
pub fn take_turn_class() -> bool {
    // SAFETY: no conditions.
    unsafe { libc::pthread_set_qos_class_self_np(CLASS, 0) == 0 }
}

/// Data behind one of macOS's own locks. ThreadSanitizer knows these; it does not know the ones in Rust's library.
pub struct Locked<T> {
    lock: UnsafeCell<libc::os_unfair_lock>,
    data: UnsafeCell<T>,
}
// SAFETY: `with` lets one thread at a time at the data.
unsafe impl<T: Send> Sync for Locked<T> {}

impl<T> Locked<T> {
    pub const fn new(data: T) -> Self {
        Self {
            lock: UnsafeCell::new(libc::OS_UNFAIR_LOCK_INIT),
            data: UnsafeCell::new(data),
        }
    }

    /// Not to be called from inside `work`: macOS ends the program.
    pub fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        struct Open(libc::os_unfair_lock_t);
        impl Drop for Open {
            fn drop(&mut self) {
                // SAFETY: this thread locked it below.
                unsafe { libc::os_unfair_lock_unlock(self.0) }
            }
        }
        // The lock is held for well under a microsecond, and going to sleep costs five.
        // SAFETY: the lock lives as long as `self` and never moves while in use, because it is only used in statics.
        unsafe {
            if !(0..64).any(|_| libc::os_unfair_lock_trylock(self.lock.get()) || rest()) {
                libc::os_unfair_lock_lock(self.lock.get());
            }
        }
        let _open = Open(self.lock.get());
        // SAFETY: the lock is held until `_open` goes, after `work`.
        work(unsafe { &mut *self.data.get() })
    }
}
fn rest() -> bool {
    breathe();
    false
}

/// Sleeps while `*word == value`, at most `limit` nanoseconds. May return early for any reason.
pub fn sleep_on(word: &AtomicU32, value: u32, limit: Option<u64>) {
    let at: *mut c_void = word.as_ptr().cast();
    // SAFETY: the word is alive for the whole call, and 4 bytes long.
    unsafe {
        match limit {
            Some(0) => 0,
            Some(ns) => libc::os_sync_wait_on_address_with_timeout(
                at,
                u64::from(value),
                4,
                libc::OS_SYNC_WAIT_ON_ADDRESS_NONE,
                libc::OS_CLOCK_MACH_ABSOLUTE_TIME,
                ns,
            ),
            None => libc::os_sync_wait_on_address(
                at,
                u64::from(value),
                4,
                libc::OS_SYNC_WAIT_ON_ADDRESS_NONE,
            ),
        }
    };
}

/// Wakes whoever sleeps on this address. **The memory may be gone already:** macOS only compares the address and answers
/// "nobody there".
pub fn wake(address: *mut u32) {
    // SAFETY: the address is never read, as said above (`turn.c` of step 1 tried it on unmapped memory).
    unsafe {
        libc::os_sync_wake_by_address_any(address.cast(), 4, libc::OS_SYNC_WAKE_BY_ADDRESS_NONE)
    };
}

/// Something that happens now and then, to wait for. It is a static, or shared through an `Arc` by all who use it
/// (`hn-win32/src/critical.rs` makes one for each wait), so that nobody can wait on memory that is gone.
#[derive(Default)]
pub struct Event(AtomicU32);
impl Event {
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }
    pub fn seen(&self) -> u32 {
        self.0.load(Acquire)
    }
    pub fn happened(&self) {
        self.0.fetch_add(1, AcqRel);
        // SAFETY: 4 bytes that live as long as `self`.
        unsafe {
            libc::os_sync_wake_by_address_all(
                self.0.as_ptr().cast(),
                4,
                libc::OS_SYNC_WAKE_BY_ADDRESS_NONE,
            )
        };
    }
    /// Waits until it happens again after `seen`.
    pub fn wait(&self, seen: u32, limit: Option<u64>) {
        sleep_on(&self.0, seen, limit);
    }
}

pub fn page() -> usize {
    // SAFETY: no conditions.
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
}

/// Memory from macOS with a page on either side that nobody may touch. Given back when dropped.
pub struct Mapping {
    at: *mut u8,
    size: usize,
}
impl Mapping {
    /// `near` 0 lets macOS choose. Otherwise the memory is at or above it, and below `end`.
    pub fn new(size: usize, near: usize, end: usize) -> Option<Self> {
        let page = page();
        let size = size.checked_next_multiple_of(page)?;
        let whole = size.checked_add(2 * page)?;
        // SAFETY: new memory. Without MAP_FIXED an address is only a wish, so nothing that exists is replaced.
        unsafe {
            let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE;
            let at = libc::mmap(near as *mut c_void, whole, libc::PROT_NONE, flags, -1, 0);
            if at == libc::MAP_FAILED {
                return None;
            }
            let mapping = Self {
                at: at.cast::<u8>().add(page),
                size,
            };
            let fits = near == 0 || at as usize >= near && at as usize + whole <= end;
            let open = libc::PROT_READ | libc::PROT_WRITE;
            (fits && libc::mprotect(mapping.at.cast(), size, open) == 0).then_some(mapping)
        }
    }
    pub fn start(&self) -> *mut u8 {
        self.at
    }
    pub fn size(&self) -> usize {
        self.size
    }
    pub fn end(&self) -> *mut u8 {
        self.at.wrapping_add(self.size)
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        let page = page();
        // SAFETY: exactly what `new` mapped; whoever drops it no longer uses it.
        unsafe { libc::munmap(self.at.sub(page).cast(), self.size + 2 * page) };
    }
}
// SAFETY: plain memory, owned by whoever holds this.
unsafe impl Send for Mapping {}

/// A stack for signal handlers, so that the fault net can still speak when a thread's own stack is full.
pub struct SignalStack(Option<Mapping>);
impl SignalStack {
    /// For the current thread. Leaves one that is already there (Rust's own threads) alone.
    pub fn install() -> Self {
        if Self::installed() {
            return Self(None);
        }
        let Some(memory) = Mapping::new(libc::SIGSTKSZ, 0, 0) else {
            loud_stop("hn-turn: no memory for a signal stack");
        };
        let stack = libc::stack_t {
            ss_sp: memory.start().cast(),
            ss_size: memory.size(),
            ss_flags: 0,
        };
        // SAFETY: the memory stays until `drop`, which switches the signal stack off first.
        if unsafe { libc::sigaltstack(&stack, null_mut()) } != 0 {
            loud_stop("hn-turn: macOS refused a signal stack");
        }
        Self(Some(memory))
    }
    pub fn installed() -> bool {
        let mut now = libc::stack_t {
            ss_sp: null_mut(),
            ss_size: 0,
            ss_flags: 0,
        };
        // SAFETY: only asks.
        unsafe { libc::sigaltstack(null(), &mut now) == 0 && now.ss_flags & libc::SS_DISABLE == 0 }
    }
}
impl Drop for SignalStack {
    fn drop(&mut self) {
        if self.0.is_some() {
            let off = libc::stack_t {
                ss_sp: null_mut(),
                ss_size: libc::SIGSTKSZ,
                ss_flags: libc::SS_DISABLE,
            };
            // SAFETY: this thread's own signal stack, which no handler is using, because no handler returns.
            unsafe { libc::sigaltstack(&off, null_mut()) };
        }
    }
}

/// `FPCR.AH`: the chip follows Intel's rules for NaN, smallest and largest. Converted code counts on it.
pub const INTEL_FLOATS: u64 = 2;

pub fn use_intel_floats() {
    // SAFETY: changes only how this thread's float instructions treat special values.
    unsafe {
        core::arch::asm!("mrs {v}, fpcr", "orr {v}, {v}, #2", "msr fpcr, {v}", v = out(reg) _, options(nostack))
    }
}

/// Starts a thread of its own, already in the class for turns. Nobody has to collect it at the end.
pub fn start_thread(
    stack: usize,
    first: extern "C" fn(*mut c_void) -> *mut c_void,
    argument: *mut c_void,
) -> Result<(), c_int> {
    // SAFETY: the attributes are set up before use and destroyed after it. `argument` is `first`'s business.
    unsafe {
        let mut attributes = std::mem::zeroed();
        libc::pthread_attr_init(&mut attributes);
        let mut thread = std::mem::zeroed();
        let steps = [
            libc::pthread_attr_setstacksize(&mut attributes, stack),
            libc::pthread_attr_set_qos_class_np(&mut attributes, CLASS, 0),
            libc::pthread_attr_setdetachstate(&mut attributes, libc::PTHREAD_CREATE_DETACHED),
        ];
        let result = match steps.into_iter().find(|&s| s != 0) {
            Some(bad) => bad,
            None => libc::pthread_create(&mut thread, &attributes, first, argument),
        };
        libc::pthread_attr_destroy(&mut attributes);
        if result == 0 { Ok(()) } else { Err(result) }
    }
}
