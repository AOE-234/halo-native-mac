//! The Mac's clock that never jumps, in nanoseconds. Core Audio's host time is the same clock in other units.
use std::time::Duration;

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}

pub fn now() -> u64 {
    // SAFETY: no conditions.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}

/// Time from now to `due`, or `None` when it is there.
pub fn until(due: u64) -> Option<Duration> {
    due.checked_sub(now())
        .filter(|&ns| ns > 0)
        .map(Duration::from_nanos)
}

/// `THREAD_TIME_CONSTRAINT_POLICY`, in ticks of the processor's clock.
#[repr(C)]
struct RealTime {
    period: u32,
    computation: u32,
    constraint: u32,
    preemptible: u32,
}

unsafe extern "C" {
    fn thread_policy_set(
        thread: libc::mach_port_t,
        policy: u32,
        info: *const RealTime,
        count: u32,
    ) -> i32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
}

/// Asks macOS for the class of sound threads for the calling thread. It wakes every other thread up to 5 ms late to save
/// power (measured, also in the class for user interaction). False if macOS refuses; the thread then stays as it was.
pub fn wake_me_on_time() -> bool {
    const POLICY: u32 = 2;
    // SAFETY: both only read or fill in what is passed, and change nothing but the calling thread's own class.
    unsafe {
        let mut ratio = [0u32; 2];
        if mach_timebase_info(&raw mut ratio) != 0 {
            return false;
        }
        let ticks = |ns: u64| (ns * u64::from(ratio[1]) / u64::from(ratio[0])) as u32;
        // Every 10 ms, usually a tenth of a millisecond of work, done within 5 ms. Others may interrupt it.
        let ask = RealTime {
            period: ticks(10_000_000),
            computation: ticks(1_000_000),
            constraint: ticks(5_000_000),
            preemptible: 1,
        };
        thread_policy_set(
            libc::pthread_mach_thread_np(libc::pthread_self()),
            POLICY,
            &raw const ask,
            4,
        ) == 0
    }
}
