//! `kernel32`'s clocks and calendar, and `MulDiv`. The engines read these every picture.
use crate::glue::set_error;
use hn_abi::{HostFunction, host_fn, host_table};
use std::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering::*, fence},
};

const ERROR_INVALID_PARAMETER: u32 = 87;
/// Seconds from 1601-01-01, where a `FILETIME` starts, to 1970-01-01.
const EPOCH_GAP_SECONDS: u64 = 11_644_473_600;
/// The same in days, seen from 1970.
const EPOCH_1601_DAYS: i64 = -134_774;
/// `QueryPerformanceFrequency`: one count is 100 ns.
const COUNTS_PER_SECOND: i64 = 10_000_000;

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}

/// A `SYSTEMTIME`: year, month, weekday from Sunday, day, hour, minute, second, millisecond.
type SystemTime = [u16; 8];

/// `mach_absolute_time` counts 24 million a second on every Apple chip (`mach_timebase_info` says 125/3).
const UPTIME_TICKS_PER_SECOND: u64 = 24_000_000;
/// What the processor's own counter runs at on the M5, for a program linked with the SDK of macOS 15 or newer. Older
/// ones see 24 million.
const COUNTER_PER_SECOND: u64 = 1_000_000_000;
const _: () = assert!(in_uptime_ticks(COUNTER_PER_SECOND) == UPTIME_TICKS_PER_SECOND);

/// The processor's counter, which also counts while the Mac sleeps. One instruction, no waiting for the ones before it.
#[inline(always)]
fn processor_counter() -> u64 {
    let count: u64;
    // SAFETY: reads a register that every program may read. Without `nomem`, so the compiler leaves it where it is.
    unsafe { asm!("mrs {}, cntvct_el0", out(reg) count, options(nostack, preserves_flags)) };
    count
}

/// The counter in ticks of `mach_absolute_time`, rounded as the processor does it.
#[inline(always)]
const fn in_uptime_ticks(count: u64) -> u64 {
    // It fits for 194 years.
    count * 3 / 125
}

/// The counter when [`ASLEEP`] was last compared with macOS' clock, or one of the two below, which no reading is near.
static COMPARED: AtomicU64 = AtomicU64::new(NEVER);
/// Ticks that the counter is ahead: how long this Mac has slept since it started.
static ASLEEP: AtomicU64 = AtomicU64::new(0);
const NEVER: u64 = 0;
/// Somebody is changing `ASLEEP`.
const BUSY: u64 = 1;
/// How long a comparison is good for: 1 ms, and no Mac sleeps and wakes in less.
const GOOD_FOR: u64 = COUNTER_PER_SECOND / 1000;

/// `mach_absolute_time` without the call: 24 million a second since this Mac started, sleep not counted. The same tick,
/// but within a nanosecond of a tick's edge it may be the one next to it, because the processor's two counters are no
/// closer than that.
/// `rdtsc` and `QueryPerformanceCounter` both come from it, so they agree. `GetTickCount` and `timeGetTime` here do count
/// sleep ([`tick_count_ms`]), so after one they are apart from these two by the time slept. (On Windows the counter
/// counts sleep too.)
#[inline]
pub fn uptime_ticks() -> u64 {
    TICKS.now(mac_ticks)
}

/// One of the game's clocks. It leaves out the time in which a match that was loaded ahead waited to be played.
///
/// One number says all, so that nobody reads half of a change: with [`STANDS`] it is what the clock shows while it stands
/// still, and without it how long it has stood still altogether.
struct GameClock(AtomicU64);
const STANDS: u64 = 1 << 63;
impl GameClock {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }
    /// `mac` reads the Mac's clock. If the game's clock stood still and went on meanwhile, both are read again: a thread can
    /// be stopped between the two for as long as the match waits.
    #[inline(always)]
    fn now(&self, mac: impl Fn() -> u64) -> u64 {
        let mut state = self.0.load(Acquire);
        loop {
            if state & STANDS != 0 {
                return state & !STANDS;
            }
            let mac = mac();
            match self.0.load(Acquire) {
                same if same == state => return mac.wrapping_sub(state),
                other => state = other,
            }
        }
    }
    fn stand(&self, still: bool, mac: u64) {
        let state = self.0.load(Relaxed);
        if still == (state & STANDS != 0) {
            return;
        }
        let other = mac.saturating_sub(state & !STANDS);
        self.0
            .store(if still { other | STANDS } else { other }, Release);
    }
}
static TICKS: GameClock = GameClock::new();
/// Nanoseconds, without and with the time in which the Mac slept.
static UPTIME: GameClock = GameClock::new();
static ALL: GameClock = GameClock::new();

/// Stops every clock that the game measures time by, and the limits of its waits, or lets them go on from there. The date
/// is not one of them. One thread at a time, with the turn.
pub fn stand_still(still: bool) {
    TICKS.stand(still, mac_ticks());
    // SAFETY: only read a clock.
    let [uptime, all] = [libc::CLOCK_UPTIME_RAW, libc::CLOCK_MONOTONIC]
        .map(|clock| unsafe { clock_gettime_nsec_np(clock) });
    UPTIME.stand(still, uptime);
    ALL.stand(still, all);
}

/// How far the clock for timers and the limits of waits is. It stands with the game's other clocks ([`stand_still`]), so
/// a timer that is kept with it is not over when a match that waited goes on.
pub fn timer_clock() -> std::time::Duration {
    std::time::Duration::from_nanos(k32_uptime_ns())
}

/// The clock for the limits of waits, in nanoseconds. For the borrowed C.
#[unsafe(no_mangle)]
extern "C" fn k32_uptime_ns() -> u64 {
    // SAFETY: only reads a clock.
    UPTIME.now(|| unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) })
}

#[inline(always)]
fn mac_ticks() -> u64 {
    let count = processor_counter();
    let compared = COMPARED.load(Acquire);
    let asleep = ASLEEP.load(Relaxed);
    // A writer takes `COMPARED` away before it changes `ASLEEP`.
    fence(Acquire);
    // Also misses if the comparison is newer than `count`, or if there was none.
    if count.wrapping_sub(compared) < GOOD_FOR && COMPARED.load(Relaxed) == compared {
        return in_uptime_ticks(count).wrapping_sub(asleep);
    }
    compare_clocks()
}

/// More of [`COUNTER_PER_SECOND`] than the two counters' edges are apart.
const EDGE: u64 = 4;

/// The processor's counter before and after a reading of macOS' clock.
#[derive(Clone, Copy)]
struct Pair {
    before: u64,
    ticks: u64,
    after: u64,
}
impl Pair {
    /// The fewest and the most ticks that the counter can be ahead. The same number if all of it was in one tick and
    /// away from its edges.
    fn ahead(&self) -> (i64, i64) {
        let than_macos = |count| in_uptime_ticks(count) as i64 - self.ticks as i64;
        (
            than_macos(self.before - EDGE),
            than_macos(self.after + EDGE),
        )
    }
}
/// How often the clocks are compared at most. At full speed the second or third time is exact.
const TRIES: usize = 8;

/// How many ticks the counter is ahead, if that can be told, and the last reading. On a slow core, on battery or in a
/// hot Mac, no reading may fit into a tick, however often it is tried, and the game must never stand still for that.
/// The number `known` from before is as good then: the Mac either slept much longer than such a reading takes, or not.
#[inline(always)]
fn compare(known: Option<i64>, mut read: impl FnMut() -> Pair) -> (Option<i64>, Pair) {
    let mut pair = read();
    for _ in 1..TRIES {
        let (fewest, most) = pair.ahead();
        if fewest == most {
            break;
        }
        pair = read();
    }
    let (fewest, most) = pair.ahead();
    let ahead = match fewest == most {
        true => Some(fewest),
        // One that takes longer than this may be one in which the Mac has slept: then both numbers fit.
        false => known
            .filter(|_| most - fewest < in_uptime_ticks(GOOD_FOR) as i64)
            .filter(|known| (fewest..=most).contains(known)),
    };
    (ahead, pair)
}

/// Asks macOS, and notes how far apart the two clocks are.
#[cold]
#[inline(never)]
fn compare_clocks() -> u64 {
    let last = COMPARED.load(Acquire);
    // Only used if nobody has changed `COMPARED` until it is written below.
    let known = (last != NEVER && last != BUSY).then(|| ASLEEP.load(Relaxed) as i64);
    let frequency: u64;
    // SAFETY: reads a register that every program may read.
    unsafe {
        asm!("mrs {}, cntfrq_el0", out(reg) frequency, options(nomem, nostack, preserves_flags))
    };
    if frequency != COUNTER_PER_SECOND {
        // SAFETY: only reads a clock.
        return unsafe { mach_absolute_time() };
    }
    let (ahead, Pair { ticks, after, .. }) = compare(known, || {
        let before = processor_counter();
        // SAFETY: only reads a clock. It waits for the instruction before it; the next one gets a fence of its own.
        let ticks = unsafe { mach_absolute_time() };
        // SAFETY: only waits.
        unsafe { asm!("isb", options(nostack, preserves_flags)) };
        let after = processor_counter();
        Pair {
            before,
            ticks,
            after,
        }
    });
    // Whoever compared meanwhile knows it better. If it cannot be told, macOS is asked again the next time.
    if let Some(ahead) = ahead
        && last != BUSY
        && COMPARED
            .compare_exchange(last, BUSY, Acquire, Relaxed)
            .is_ok()
    {
        fence(Release);
        ASLEEP.store(ahead as u64, Relaxed);
        COMPARED.store(after, Release);
    }
    ticks
}

/// The counter of `QueryPerformanceCounter`.
fn counter() -> u64 {
    // 10 million of 24 million. The compiler makes a multiplication of it.
    uptime_ticks() * 5 / 12
}

/// What `GetTickCount64` counts. `GetTickCount` and `timeGetTime` are its low half.
pub fn tick_count_ms() -> u64 {
    // SAFETY: only reads a clock.
    ALL.now(|| unsafe { clock_gettime_nsec_np(libc::CLOCK_MONOTONIC) }) / 1_000_000
}

fn realtime() -> libc::timespec {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: fills the structure it is given. This clock is always there.
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut now) };
    now
}

/// Now as a `FILETIME`: 100 ns steps since 1601, UTC.
fn filetime_now() -> u64 {
    let now = realtime();
    (now.tv_sec as u64 + EPOCH_GAP_SECONDS) * 10_000_000 + now.tv_nsec as u64 / 100
}

/// [`filetime_now`] for the borrowed C.
#[unsafe(no_mangle)]
extern "C" fn k32_filetime_now() -> u64 {
    filetime_now()
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u32;
    let month_from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + i64::from(day_of_era) - 719_468
}

/// Year, month and day of a day counted from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u32;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = i64::from(year_of_era) + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_in(year: u16, month: u16) -> u16 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// What Windows accepts. The weekday is not looked at.
fn valid(&[year, month, _, day, hour, minute, second, ms]: &SystemTime) -> bool {
    (1601..=30827).contains(&year)
        && (1..=12).contains(&month)
        && day >= 1
        && day <= days_in(year, month)
        && hour < 24
        && minute < 60
        && second < 60
        && ms < 1000
}

/// Of a [`valid`] time.
fn to_filetime(&[year, month, _, day, hour, minute, second, ms]: &SystemTime) -> u64 {
    let days = days_from_civil(year.into(), month.into(), day.into()) - EPOCH_1601_DAYS;
    let minutes = (days * 24 + i64::from(hour)) * 60 + i64::from(minute);
    ((minutes * 60 + i64::from(second)) * 1000 + i64::from(ms)) as u64 * 10_000
}

fn from_filetime(filetime: u64) -> SystemTime {
    let ms = filetime / 10_000;
    let days = (ms / 86_400_000) as i64;
    let rest = ms % 86_400_000;
    let (year, month, day) = civil_from_days(days + EPOCH_1601_DAYS);
    [
        year as u16,
        month as u16,
        // 1601-01-01 was a Monday.
        ((days + 1) % 7) as u16,
        day as u16,
        (rest / 3_600_000) as u16,
        (rest / 60_000 % 60) as u16,
        (rest / 1000 % 60) as u16,
        (rest % 1000) as u16,
    ]
}

/// Now, in this Mac's time zone.
fn local_now() -> SystemTime {
    let now = realtime();
    // SAFETY: a `tm` is numbers and a pointer, all of which may be zero.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both point to the right structures.
    unsafe { libc::localtime_r(&now.tv_sec, &mut tm) };
    [
        (tm.tm_year + 1900) as u16,
        (tm.tm_mon + 1) as u16,
        tm.tm_wday as u16,
        tm.tm_mday as u16,
        tm.tm_hour as u16,
        tm.tm_min as u16,
        tm.tm_sec as u16,
        (now.tv_nsec / 1_000_000) as u16,
    ]
}

/// Writes a result where the game asked for it. A null place is refused instead of ending the program.
///
/// # Safety
/// `place` is null or has room for a `T`.
unsafe fn give<T>(place: *mut T, value: T) -> u32 {
    if place.is_null() {
        set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    // SAFETY: the caller's promise. The game need not line it up.
    unsafe { place.write_unaligned(value) };
    1
}

// SAFETY, for all of these: the game passes the places that Windows asks for.
host_fn! {
    fn SystemTimeToFileTime(time: *const SystemTime, filetime: *mut u64) -> u32 {
        // SAFETY: a `SYSTEMTIME` of the game, or null.
        let time = (!time.is_null()).then(|| unsafe { time.read_unaligned() });
        match time {
            // SAFETY: see above.
            Some(time) if valid(&time) => unsafe { give(filetime, to_filetime(&time)) },
            _ => {
                set_error(ERROR_INVALID_PARAMETER);
                0
            }
        }
    }
}
host_fn! {
    fn GetSystemTimeAsFileTime(filetime: *mut u64) {
        // SAFETY: see above.
        unsafe { give(filetime, filetime_now()) };
    }
}
host_fn! {
    fn GetSystemTime(time: *mut SystemTime) {
        // SAFETY: see above.
        unsafe { give(time, from_filetime(filetime_now())) };
    }
}
host_fn! {
    fn GetLocalTime(time: *mut SystemTime) {
        // SAFETY: see above.
        unsafe { give(time, local_now()) };
    }
}
host_fn! {
    fn CompareFileTime(first: *const u64, second: *const u64) -> u32 {
        if first.is_null() || second.is_null() {
            set_error(ERROR_INVALID_PARAMETER);
            return 0;
        }
        // SAFETY: two `FILETIME`s of the game, which need not be lined up.
        let (first, second) = unsafe { (first.read_unaligned(), second.read_unaligned()) };
        first.cmp(&second) as i32 as u32
    }
}
host_fn! {
    fn QueryPerformanceFrequency(frequency: *mut i64) -> u32 {
        // SAFETY: see above.
        unsafe { give(frequency, COUNTS_PER_SECOND) }
    }
}
host_fn! {
    fn QueryPerformanceCounter(count: *mut i64) -> u32 {
        // SAFETY: see above.
        unsafe { give(count, counter() as i64) }
    }
}
host_fn! {
    fn GetTickCount() -> u32 {
        tick_count_ms() as u32
    }
}
host_fn! {
    /// `a * b / c`, rounded half away from zero; -1 if it cannot be done.
    fn MulDiv(a: i32, b: i32, c: i32) -> u32 {
        let (mut a, b, mut c) = (i64::from(a), i64::from(b), i64::from(c));
        if c == 0 {
            return u32::MAX;
        }
        if c < 0 {
            (a, c) = (-a, -c);
        }
        let product = a * b;
        let half = if product < 0 { -(c / 2) } else { c / 2 };
        i32::try_from((product + half) / c).unwrap_or(-1) as u32
    }
}

pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": SystemTimeToFileTime, GetSystemTimeAsFileTime, GetSystemTime, GetLocalTime, CompareFileTime,
        QueryPerformanceFrequency, QueryPerformanceCounter, GetTickCount, MulDiv
};

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::{GuestCtx, GuestFn};
    use std::time::{Duration, UNIX_EPOCH};

    unsafe extern "C-unwind" {
        fn h_last_error_place() -> *mut u32;
    }

    fn last_error() -> u32 {
        // SAFETY: a variable of this thread.
        unsafe { *h_last_error_place() }
    }

    /// As converted code calls: arguments in registers, the function takes the return address off.
    fn call(function: GuestFn, args: &[u64]) -> u64 {
        // SAFETY: all zero is a set of registers.
        let mut ctx: GuestCtx = unsafe { std::mem::zeroed() };
        let arg = |i| args.get(i).copied().unwrap_or(0);
        (ctx.rcx, ctx.rdx, ctx.r8) = (arg(0), arg(1), arg(2));
        ctx.rsp = 0x1000;
        // SAFETY: at most three arguments, so nothing reads the stack.
        unsafe { function(&mut ctx) };
        assert_eq!(ctx.rsp, 0x1008);
        ctx.rax
    }

    fn address<T>(place: &mut T) -> u64 {
        std::ptr::from_mut(place) as u64
    }

    fn unix_seconds() -> u64 {
        UNIX_EPOCH.elapsed().expect("after 1970").as_secs()
    }

    fn close(filetime: u64, seconds: u64) -> bool {
        (filetime / 10_000_000)
            .checked_sub(EPOCH_GAP_SECONDS)
            .is_some_and(|unix| unix.abs_diff(seconds) <= 2)
    }

    #[test]
    fn performance_counter_counts_100_ns() {
        let mut frequency = 0i64;
        assert_eq!(
            call(QueryPerformanceFrequency, &[address(&mut frequency)]),
            1
        );
        assert_eq!(frequency, 10_000_000);
        let read = || {
            let mut count = 0i64;
            assert_eq!(call(QueryPerformanceCounter, &[address(&mut count)]), 1);
            count
        };
        let mut before = read();
        for _ in 0..10_000 {
            let now = read();
            assert!(now >= before);
            before = now;
        }
        let (start, clock) = (read(), std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(50));
        let counted = read() - start;
        let outer = clock.elapsed().as_nanos() as i64 / 100;
        assert!(
            (490_000..=outer + 10_000).contains(&counted),
            "{counted} of {outer}"
        );
    }

    #[test]
    fn a_slow_core_never_holds_the_game_up() {
        // Nothing fits into one tick of 41.7 ns: a comparison takes 140. The counter is 5000 ticks ahead.
        let mut tries = 0;
        let mut slow = |known| {
            tries = 0;
            compare(known, || {
                tries += 1;
                assert!(tries < 1000, "it never gives up");
                let before = 1_000_000 * tries;
                Pair {
                    before,
                    ticks: in_uptime_ticks(before + 100) - 5000,
                    after: before + 140,
                }
            })
            .0
        };
        assert_eq!(slow(None), None, "no guess");
        assert_eq!(slow(Some(5000)), Some(5000));
        assert_eq!(slow(Some(4000)), None, "the Mac slept since");
        // The Mac falls asleep in the middle of a reading, for a minute.
        let minute = 60 * COUNTER_PER_SECOND;
        let asleep = || Pair {
            before: minute,
            ticks: in_uptime_ticks(minute) - 5000,
            after: 2 * minute,
        };
        assert_eq!(
            compare(Some(5000), asleep).0,
            None,
            "ahead by a minute more"
        );
        // One that fits is taken at once.
        let mut tries = 0;
        let (ahead, _) = compare(Some(9), || {
            tries += 1;
            // 1,000 ticks are 41,666.7 ns, so this lies in the middle of the next one.
            Pair {
                before: 41_680,
                ticks: 990,
                after: 41_695,
            }
        });
        assert_eq!((tries, ahead), (1, Some(10)));
    }

    /// Every reading lies between macOS' own just before and just after it. Next to a tick's edge, and only there, it may
    /// be one tick outside.
    #[test]
    fn uptime_is_mach_absolute_time() {
        // SAFETY: only reads a clock.
        let mach = || unsafe { mach_absolute_time() };
        let compare = || {
            let before = mach();
            let ours = uptime_ticks();
            // SAFETY: only waits: ours is read before the next one.
            unsafe { asm!("isb") };
            let after = mach();
            assert!(
                before <= ours + 1 && ours <= after + 1,
                "{before} {ours} {after}"
            );
            before <= ours && ours <= after
        };
        const READINGS: usize = 2_000_000;
        let outside = (0..READINGS).filter(|_| !compare()).count();
        // An edge is 2 of a tick's 42 nanoseconds. A wrong difference would put half of them outside or more.
        assert!(outside < READINGS / 20, "{outside} of {READINGS}");
        // Every one of these compares the clocks anew.
        let outside = (0..100)
            .filter(|_| {
                std::thread::sleep(Duration::from_millis(2));
                !compare()
            })
            .count();
        assert!(outside < 20, "{outside} of 100");
        let mut frequency = [0u32; 2];
        unsafe extern "C" {
            fn mach_timebase_info(ratio: *mut [u32; 2]) -> i32;
        }
        // SAFETY: room for both numbers.
        assert_eq!(unsafe { mach_timebase_info(&mut frequency) }, 0);
        assert_eq!(frequency, [125, 3]);
    }

    #[test]
    fn the_counter_is_what_it_was_with_macos_clock() {
        // The old way: nanoseconds, then hundreds of them.
        for ticks in (0..1u64 << 50).step_by((1 << 33) + 12_345) {
            assert_eq!(ticks * 5 / 12, ticks * 125 / 3 / 100);
        }
        // hn-h3's pace compares its own reading of CLOCK_UPTIME_RAW with the game's counter.
        // SAFETY: only reads a clock.
        let raw = || unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) } / 100;
        for _ in 0..200_000 {
            let (before, ours) = (raw(), counter());
            // SAFETY: only waits.
            unsafe { asm!("isb") };
            assert!(before <= ours + 1 && ours <= raw() + 1);
        }
    }

    #[test]
    fn a_game_clock_leaves_out_the_time_it_stood() {
        let clock = GameClock::new();
        let at = |mac| clock.now(|| mac);
        assert_eq!(at(1000), 1000);
        clock.stand(true, 1100);
        // Said twice it is the same.
        clock.stand(true, 1500);
        assert_eq!((at(1200), at(9000)), (1100, 1100));
        clock.stand(false, 9000);
        clock.stand(false, 9500);
        assert_eq!((at(9000), at(9010)), (1100, 1110));
        clock.stand(true, 9100);
        clock.stand(false, 9200);
        assert_eq!(at(9200), 1200);
    }

    /// The match waits and goes on while a thread is between its two looks.
    #[test]
    fn a_wait_in_the_middle_of_a_reading_is_left_out_once() {
        let clock = GameClock::new();
        let looks = std::cell::Cell::new(0);
        let now = clock.now(|| {
            looks.set(looks.get() + 1);
            if looks.get() > 1 {
                return 9010;
            }
            clock.stand(true, 1100);
            clock.stand(false, 9000);
            1050
        });
        assert_eq!((now, looks.get()), (1110, 2));
        // It begins to stand still: what the clock shows then, not a moment before.
        let now = clock.now(|| {
            clock.stand(true, 9100);
            9050
        });
        assert_eq!(now, 1200);
    }

    /// A reading handed to another thread is never later than that thread's next one.
    #[test]
    fn the_counter_never_goes_back_between_threads() {
        const HANDOVERS: u64 = 300_000;
        let last = AtomicU64::new(0);
        std::thread::scope(|scope| {
            for me in 0..2 {
                let last = &last;
                scope.spawn(move || {
                    for _ in 0..HANDOVERS {
                        let before = loop {
                            let seen = last.load(Acquire);
                            if seen % 2 == me {
                                break seen / 2;
                            }
                            std::hint::spin_loop();
                        };
                        let now = uptime_ticks();
                        assert!(now >= before, "{now} after {before}");
                        last.store(now * 2 + (1 - me), Release);
                    }
                });
            }
        });
    }

    /// `cargo test --release -p hn-win32 -- --ignored --nocapture cost`: what one reading costs, old and new.
    #[test]
    #[ignore = "measures, checks nothing"]
    fn cost_of_a_reading() {
        let cost = |read: &dyn Fn() -> u64| {
            let run = || {
                let start = std::time::Instant::now();
                (0..1_000_000).for_each(|_| {
                    std::hint::black_box(read());
                });
                start.elapsed().as_nanos() as f64 / 1e6
            };
            (0..15).map(|_| run()).fold(f64::MAX, f64::min)
        };
        // SAFETY: only read clocks.
        let (mach, raw) = unsafe {
            (
                cost(&|| mach_absolute_time() * 125 / std::hint::black_box(3) / 100),
                cost(&|| clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) * 3),
            )
        };
        println!(
            "QueryPerformanceCounter {mach:.2} -> {:.2} ns, rdtsc {raw:.2} -> {:.2} ns",
            cost(&counter),
            cost(&|| uptime_ticks() * 125)
        );
    }

    #[test]
    fn tick_counts_agree_and_go_forwards() {
        let mut before = tick_count_ms();
        for _ in 0..1000 {
            let low = call(GetTickCount, &[]);
            let now = tick_count_ms();
            assert!(now >= before && low <= u64::from(u32::MAX));
            // `low` was read between the two.
            assert!((low as u32).wrapping_sub(before as u32) <= (now - before) as u32);
            before = now;
        }
        std::thread::sleep(Duration::from_millis(30));
        assert!(tick_count_ms() - before >= 29);
    }

    #[test]
    fn system_times_are_now() {
        let seconds = unix_seconds();
        let mut filetime = 0u64;
        call(GetSystemTimeAsFileTime, &[address(&mut filetime)]);
        assert!(close(filetime, seconds) && close(k32_filetime_now(), seconds));
        let mut utc: SystemTime = [0; 8];
        call(GetSystemTime, &[address(&mut utc)]);
        assert!(utc[0] >= 2026 && valid(&utc));
        assert!(close(to_filetime(&utc), seconds));
        // Local time is UTC moved by the zone's offset, which `localtime_r` also says by itself.
        let mut local: SystemTime = [0; 8];
        call(GetLocalTime, &[address(&mut local)]);
        assert!(local[0] >= 2026 && valid(&local));
        let now = seconds as libc::time_t;
        // SAFETY: as in `local_now`.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both point to the right structures.
        unsafe { libc::localtime_r(&now, &mut tm) };
        assert!(close(
            to_filetime(&local),
            seconds.wrapping_add_signed(tm.tm_gmtoff)
        ));
        assert_eq!(local[2], from_filetime(to_filetime(&local))[2], "weekday");
    }

    #[test]
    fn calendar() {
        // Windows' own numbers for known moments.
        let known: [(SystemTime, u64); 4] = [
            ([1601, 1, 1, 1, 0, 0, 0, 0], 0),
            ([1970, 1, 4, 1, 0, 0, 0, 0], 116_444_736_000_000_000),
            ([2000, 2, 2, 29, 12, 34, 56, 789], 125_963_012_967_890_000),
            ([2026, 12, 5, 25, 0, 0, 0, 0], 134_426_304_000_000_000),
        ];
        for (time, filetime) in known {
            assert_eq!(to_filetime(&time), filetime, "{time:?}");
            assert_eq!(from_filetime(filetime), time);
        }
        // Every day of 900 years, counted one by one.
        let (mut year, mut month, mut day) = (1601, 1, 1);
        for number in 0..900 * 365u64 {
            let time = [year, month, ((number + 1) % 7) as u16, day, 23, 59, 59, 999];
            let filetime = (number * 86_400_000 + 86_399_999) * 10_000;
            assert_eq!(to_filetime(&time), filetime);
            assert_eq!(from_filetime(filetime + 9_999), time);
            day += 1;
            if day > days_in(year, month) {
                (day, month) = (1, month % 12 + 1);
                year += u16::from(month == 1);
            }
        }
    }

    #[test]
    fn bad_times_and_null_places_are_refused() {
        let mut out = 7u64;
        for mut time in [
            [1600, 12, 0, 31, 0, 0, 0, 0],
            [2025, 2, 0, 29, 0, 0, 0, 0],
            [2100, 2, 0, 29, 0, 0, 0, 0],
            [2026, 13, 0, 1, 0, 0, 0, 0],
            [2026, 1, 0, 0, 0, 0, 0, 0],
            [2026, 1, 0, 1, 24, 0, 0, 0],
            [2026, 1, 0, 1, 0, 0, 0, 1000u16],
        ] {
            set_error(0);
            let args = [address(&mut time), address(&mut out)];
            assert_eq!(call(SystemTimeToFileTime, &args), 0, "{time:?}");
            assert_eq!((last_error(), out), (ERROR_INVALID_PARAMETER, 7));
        }
        let mut good: SystemTime = [1970, 1, 0, 1, 0, 0, 1, 0];
        let args = [address(&mut good), address(&mut out)];
        assert_eq!(call(SystemTimeToFileTime, &args), 1);
        assert_eq!(out, 116_444_736_010_000_000);

        let good = address(&mut good);
        let refused: [(GuestFn, [u64; 2]); 5] = [
            (SystemTimeToFileTime, [0, address(&mut out)]),
            (SystemTimeToFileTime, [good, 0]),
            (QueryPerformanceFrequency, [0, 0]),
            (QueryPerformanceCounter, [0, 0]),
            (CompareFileTime, [0, address(&mut out)]),
        ];
        for (function, args) in refused {
            set_error(0);
            assert_eq!(call(function, &args), 0);
            assert_eq!(last_error(), ERROR_INVALID_PARAMETER);
        }
        for function in [GetSystemTimeAsFileTime, GetSystemTime, GetLocalTime] {
            set_error(0);
            call(function, &[0]);
            assert_eq!(last_error(), ERROR_INVALID_PARAMETER);
        }
    }

    #[test]
    fn compare_and_mul_div() {
        let (mut small, mut big) = (1u64, u64::MAX);
        let (small, big) = (address(&mut small), address(&mut big));
        assert_eq!(call(CompareFileTime, &[small, big]), u64::from(u32::MAX));
        assert_eq!(call(CompareFileTime, &[big, small]), 1);
        assert_eq!(call(CompareFileTime, &[big, big]), 0);
        let mul_div = |a: i32, b: i32, c: i32| {
            let rax = call(MulDiv, &[a as u64, b as u64, c as u64]);
            assert!(rax <= u64::from(u32::MAX));
            rax as i32
        };
        assert_eq!(mul_div(10, 3, 4), 8);
        assert_eq!(mul_div(-10, 3, 4), -8);
        assert_eq!(mul_div(10, 3, -4), -8);
        assert_eq!(mul_div(7, 1, 3), 2);
        assert_eq!(mul_div(i32::MAX, 2, 2), i32::MAX);
        assert_eq!(mul_div(i32::MIN, 1, 1), i32::MIN);
        assert_eq!(mul_div(i32::MIN, i32::MIN, 1), -1);
        assert_eq!(mul_div(i32::MIN, 1, -1), -1);
        assert_eq!(mul_div(1, 1, 0), -1);
    }
}
