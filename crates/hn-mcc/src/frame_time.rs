//! Keeps the game at 60 steps in each real second, at an even rate of pictures, for Halo 3, ODST, Reach, Halo 4 and
//! Groundhog. Each engine's crate says in its `pace.rs` where its fields live.
//!
//! One function waits until the next picture is due and answers how many seconds passed since the last one. If the wait
//! ends late it answers the whole time, but moves its own starting point only by the time it wanted to wait. So it
//! counts every delay twice, and the game runs too fast: 66 to 71 steps a second at 60 pictures.
//!
//! While a match runs and the limiter is on, [`run`] waits until the next grid point outside the cooperative turn,
//! eliminating the engine's `SleepEx` + 2 ms `QueryPerformanceCounter` busy-spin. On a screen the pictures wait for the
//! screen, not for this clock: the wait ends early by [`LEAD`] of a pass and the grid follows the screen slowly. Outside
//! a match (loading/menus) or when [`install`] has not been called, [`run`] falls back to clamping the engine's answer
//! to how far its starting point moved.
use hn_abi::{
    GuestCtx, HookOriginalFn, TurnScheduler, Xmm, memory::image_base, services::blocking,
    thread_block,
};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering::*},
};

/// Where one engine keeps what this needs.
pub struct Places {
    /// The engine's image slot.
    pub slot: u32,
    /// Offset of the engine's number for its data of a thread.
    pub index: u64,
    /// Place of the address of the match in that data.
    pub match_ptr: usize,
    /// Place of the "running" flag inside the match.
    pub runs: usize,
    /// Place of the address of the frame times in that data.
    pub times: usize,
    /// Place of the starting point in the frame times.
    pub start: usize,
    /// Offset of the u32 limiter-enabled flag in the engine image.
    pub limited: u64,
    /// Offset of the f32 wanted frame time (seconds) in the engine image.
    pub wanted: u64,
}

/// `QueryPerformanceFrequency` of `hn-win32`.
const SECOND: f64 = 10_000_000.0;
/// Part of a pass by which the screen's own rhythm may be ahead of the grid.
const LEAD: f64 = 0.5;
/// How much of its distance to the real time the grid makes up in one pass, and the most it stretches a pass for that.
const FOLLOW: f64 = 0.02;
const STRETCH: f64 = 0.01;

struct Pace {
    turns: &'static dyn TurnScheduler,
    screen: bool,
}
static PACE: OnceLock<Pace> = OnceLock::new();

/// The match was told to end, and nobody sees it any more.
static HURRIES: AtomicBool = AtomicBool::new(false);
/// From now on each pass is told as [`FASTER`] of them. The engine takes the same steps, one after the other, only more of
/// them for each picture: by its own clock Halo 3 shows its results for 7 s before it finishes the film, and a mission hands
/// over its last checkpoint after 2 s.
pub fn hurry() {
    HURRIES.store(true, Release);
}
const FASTER: f64 = 8.0;
/// The engines take no more for one pass.
const LONGEST: f64 = 0.1;
/// What the engine hears of a pass by which the grid moved so many seconds.
fn told(moved: f64, hurries: bool) -> f64 {
    (if hurries { moved * FASTER } else { moved }).min(LONGEST)
}

thread_local! {
    static IN_PACED_CALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `true` while the current thread is inside the engine's frame-time function with its clock set back.
pub fn in_paced_call() -> bool {
    IN_PACED_CALL.with(std::cell::Cell::get)
}

/// Before the engine starts. `screen`: pictures are shown, so the screen sets the rhythm.
pub fn install(turns: &'static dyn TurnScheduler, screen: bool) {
    let new = Pace { turns, screen };
    if PACE.set(new).is_err() {
        hn_abi::loud_stop("the pace was set twice");
    }
}

/// `QueryPerformanceCounter`: the same clock as hn-win32's, which macOS also calls `mach_absolute_time`.
pub(crate) fn ticks() -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: room for one time.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut now) };
    now.tv_sec * 10_000_000 + now.tv_nsec / 100 - crate::ahead::stood()
}

/// Until this time, without the turn. macOS may wake a thread late, so the last bit is spent awake.
fn wait_until(end: i64) {
    const AWAKE: i64 = 5_000; // 0.5 ms
    let ahead = end - ticks() - AWAKE;
    if ahead > 0 {
        std::thread::sleep(std::time::Duration::from_nanos(ahead as u64 * 100));
    }
    while ticks() < end {
        std::hint::spin_loop();
    }
}

/// A pass that comes later than this part of itself is late, and one within half of it has caught up.
const LATE: f64 = 0.25;
/// Pictures come at a lower rate for good after so many late passes, of which each good one takes away two, or after so
/// many in a row that each took half as long again as they should. A crowded moment at 120 pictures a second is shorter:
/// 60 passes in Halo 4's Haven, with never five long ones in a row.
const SLOW: u32 = 75;
const LONG: u32 = 5;

/// Whether pictures come at a lower rate than wanted.
#[derive(Clone, Copy, Default)]
struct Rate {
    late: u32,
    long: u32,
    slow: bool,
    /// How far the base was behind the last pass.
    behind: i64,
}
thread_local! {
    static RATE: std::cell::Cell<Rate> = std::cell::Cell::default();
}
impl Rate {
    /// How far the base moves for a pass that is `now` counts after it, and whether the grid starts again there.
    ///
    /// The screen shows single late pictures evenly, so they are told as if they were on time. At a lower rate that would
    /// be short steps with a long one after each few, which looks like judder: then the time by which a pass is too late
    /// is told as well, the more of it the later it is. That settles at even steps of the true length.
    fn step(&mut self, now: i64, wanted: f64) -> (i64, bool) {
        let late = now as f64 - wanted;
        let enough = if self.slow { LATE / 2.0 } else { LATE };
        self.late = match late > wanted * enough {
            true => (self.late + 1).min(SLOW),
            false => self.late.saturating_sub(2),
        };
        self.long = match (now - self.behind) as f64 > wanted * 1.5 {
            true => (self.long + 1).min(LONG),
            false => 0,
        };
        if self.long == LONG {
            self.late = SLOW;
        }
        self.slow = self.late == SLOW || self.slow && self.late > 0;
        if late > wanted {
            self.behind = 0;
            return (now, true);
        }
        let stretch = (late * FOLLOW).clamp(-wanted * STRETCH, wanted * STRETCH);
        let mut moved = (wanted + stretch).round() as i64;
        if self.slow {
            let more = (late - wanted * LATE).max(0.0) / (1.0 - LATE);
            moved = now.min(moved + more.round() as i64);
        }
        self.behind = now - moved;
        (moved, false)
    }
}

/// The engine's answer, or the time its starting point moved by if that is less. The engine's own limits on a very
/// long picture stay as they are.
fn answer(seconds: f32, before: i64, after: i64) -> f32 {
    let moved = (after.wrapping_sub(before) as f64 / SECOND) as f32;
    if moved >= 0.0 {
        seconds.min(moved)
    } else {
        seconds
    }
}

/// The loop's last pass and the wanted time, if a match runs and the limiter is on.
///
/// # Safety
/// `block` is the engine's data for this thread, the thread holds the turn, and the engine is loaded.
unsafe fn running(block: *const u8, places: &Places) -> Option<(*mut i64, f64)> {
    // SAFETY: the caller's promise; the engine reads the same places in the same order.
    unsafe {
        let of = block.add(places.match_ptr).cast::<*const u8>().read();
        let clock = block.add(places.times).cast::<*mut u8>().read();
        if clock.is_null()
            || of.is_null()
            || *of.add(places.runs) == 0
            || *of != 0
            || *of.add(1) == 0
        {
            return None;
        }
        let engine = image_base(places.slot);
        let limited = ((engine + places.limited) as *const u32).read() != 0;
        let wanted = f64::from(((engine + places.wanted) as *const f32).read());
        (limited && (0.004..0.1).contains(&wanted))
            .then(|| (clock.add(places.start).cast(), wanted * SECOND))
    }
}

/// Runs the engine's function with off-turn pacing during play, or corrects its answer outside play.
///
/// # Safety
/// Called by converted code as the function itself would be, with the engine at `places`.
pub unsafe fn run(ctx: *mut GuestCtx, original: HookOriginalFn, places: &Places) {
    // SAFETY: the engine's own function reads the same places in the same order.
    unsafe {
        let index = ((image_base(places.slot) + places.index) as *const u32).read();
        let block = thread_block((*ctx).gs_base as *const u8, index);
        if let Some(pace) = PACE.get()
            && let Some((last, wanted)) = running(block, places)
        {
            let before = last.read();
            let early = if pace.screen { LEAD } else { 0.0 };
            let end = before + (wanted * (1.0 - early)) as i64;
            if ticks() < end {
                blocking(pace.turns, || wait_until(end));
            }
            let mut rate = RATE.get();
            let (moved, _) = rate.step(ticks() - before, wanted);
            RATE.set(rate);
            // The function finds its time already over, so it neither sleeps nor spins.
            // Keep the turn while the clock is temporarily rolled back so no other thread observes it.
            struct Reset;
            impl Drop for Reset {
                fn drop(&mut self) {
                    IN_PACED_CALL.with(|flag| flag.set(false));
                }
            }
            last.write(ticks() - 2 * wanted as i64);
            IN_PACED_CALL.with(|flag| flag.set(true));
            let _reset = Reset;
            original(ctx);
            drop(_reset);
            last.write(before + moved);
            (*ctx).xmm[0] =
                Xmm::from_f32(told(moved as f64 / SECOND, HURRIES.load(Acquire)) as f32);
            return;
        }
        let start = || {
            thread_block((*ctx).gs_base as *const u8, index)
                .add(places.times)
                .cast::<*const u8>()
                .read()
                .add(places.start)
                .cast::<i64>()
                .read()
        };
        let before = start();
        original(ctx);
        let seconds = f32::from_bits((*ctx).xmm[0].0[0] as u32);
        (*ctx).xmm[0] = Xmm::from_f32(answer(seconds, before, start()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WANTED_120: f64 = SECOND / 120.0;

    /// Plays passes that end at these times and gives the game's seconds.
    fn play(ends: impl Iterator<Item = f64>) -> (f64, f64, usize) {
        let (mut rate, mut base, mut end, mut again) = (Rate::default(), 0i64, 0.0, 0);
        for at in ends {
            end = at * SECOND;
            let (moved, restart) = rate.step(end as i64 - base, WANTED_120);
            base += moved;
            again += usize::from(restart);
        }
        (base as f64 / SECOND, end / SECOND, again)
    }

    #[test]
    fn late_pictures_add_up_to_real_time() {
        // Every wait of 16.667 ms ends 2.5 ms late; the engine moves its starting point by 16.667 ms.
        let (step, late) = (166_670i64, 25_000i64);
        let total: f32 = (0..60)
            .map(|n| answer((step + late) as f32 / 1e7, n * step, (n + 1) * step))
            .sum();
        assert!((total - 1.0).abs() < 0.001, "{total}");
    }

    #[test]
    fn only_a_match_that_nobody_sees_any_more_hurries() {
        assert_eq!(told(1.0 / 120.0, false), 1.0 / 120.0);
        // Four steps for each picture.
        assert!((told(1.0 / 120.0, true) * 60.0 - 4.0).abs() < 1e-9);
        assert_eq!((told(0.05, true), told(0.3, false)), (LONGEST, LONGEST));
    }

    #[test]
    fn the_engines_own_limits_stay() {
        assert_eq!(answer(0.1, 0, 50_000_000), 0.1);
        assert_eq!(answer(0.0, 0, 50_000_000), 0.0);
        assert_eq!(answer(0.02, 5, 0), 0.02);
    }

    #[test]
    fn oversleeping_is_never_counted_twice() {
        // Every wait ends up to 2 ms late: the engine's own way would run a fifth too fast.
        let late = |n: u64| n as f64 / 120.0 + 0.002 * ((n * 7919 % 100) as f64 / 100.0);
        let (game, real, again) = play((1..=7200).map(late));
        assert!((game - real).abs() < 0.005, "{game} for {real}");
        assert_eq!(again, 0);
    }

    #[test]
    fn the_grid_follows_a_screen_that_is_not_quite_120() {
        for hz in [119.88, 120.0, 120.12] {
            let (game, real, again) = play((1..=14400).map(|n| n as f64 / hz));
            assert!((game - real).abs() < 0.005, "{hz}: {game} for {real}");
            assert_eq!(again, 0);
        }
    }

    #[test]
    fn a_long_hole_is_real_time_too() {
        let ends = (1..=100).chain(130..=200).map(|n| n as f64 / 120.0);
        let (game, real, again) = play(ends);
        assert!((game - real).abs() < 1e-3, "{game} for {real}");
        assert_eq!(again, 1);
    }

    /// Picture times of `hz`, `count` of them after `from`, each up to 0.3 ms off.
    fn pictures(from: f64, hz: f64, count: u64) -> impl Iterator<Item = f64> {
        (1..=count).map(move |n| from + n as f64 / hz + 0.0003 * ((n * 7919 % 100) as f64 / 100.0))
    }
    /// Which steps told to the game are more than 2.5 ms off the time between their two pictures.
    fn uneven(times: impl Iterator<Item = f64>) -> Vec<usize> {
        let (mut rate, mut base, mut before) = (Rate::default(), 0i64, 0.0);
        let mut off = |at: f64| {
            let moved = rate.step((at * SECOND) as i64 - base, WANTED_120).0;
            base += moved;
            let off = moved as f64 / SECOND - (at - before);
            before = at;
            off.abs() > 0.0025
        };
        let all = times.enumerate();
        all.filter_map(|(n, at)| off(at).then_some(n)).collect()
    }
    /// After how many passes a lower rate is told evenly, and how many of them may be uneven.
    fn settled(hz: f64) -> (usize, usize) {
        match hz {
            ..80.0 => (5, 4),
            ..100.0 => (100, 75),
            _ => (400, 75),
        }
    }

    #[test]
    fn a_steady_rate_gives_even_steps() {
        for hz in [
            40.0, 50.0, 60.0, 72.0, 75.0, 90.0, 100.0, 110.0, 115.0, 119.88, 120.0,
        ] {
            let off = uneven(pictures(0.0, hz, 2000));
            let (passes, most) = settled(hz);
            assert!(
                off.len() <= most && off.iter().all(|&n| n < passes),
                "{hz} pictures a second: {} uneven steps, the last is {:?}",
                off.len(),
                off.last()
            );
            let (game, real, _) = play(pictures(0.0, hz, 2000));
            assert!((game - real).abs() < 0.005, "{hz}: {game} for {real}");
        }
    }

    #[test]
    fn a_heavy_scene_comes_and_goes() {
        for hz in [40.0, 50.0, 60.0, 72.0, 90.0, 100.0, 110.0, 115.0] {
            let times = || {
                pictures(0.0, 120.0, 240)
                    .chain(pictures(2.0, hz, 5 * hz as u64))
                    .chain(pictures(7.0, 120.0, 240))
            };
            let off = uneven(times());
            let (passes, most) = settled(hz);
            assert!(
                off.len() <= most && off.iter().all(|n| (240..240 + passes).contains(n)),
                "120, {hz}, 120: {off:?}"
            );
            let (game, real, _) = play(times());
            assert!((game - real).abs() < 0.005, "{hz}: {game} for {real}");
        }
    }

    /// One second of Halo 4's Haven on a screen at 120 (Report 91, steps 594 to 663), after all four let go of the
    /// trigger: how long each pass took, in tenths of a millisecond. The screen showed most of these pictures evenly, so
    /// each pass is told as on time, or it is a whole one too late.
    #[test]
    fn a_crowded_moment_at_120_is_no_lower_rate() {
        const TOOK: [i64; 120] = [
            82, 85, 82, 84, 84, 83, 84, 82, 83, 83, 84, 82, 83, 85, 82, 83, 85, 84, 83, 84, 108,
            115, 143, 126, 134, 116, 108, 113, 100, 119, 107, 157, 133, 110, 144, 120, 108, 98,
            128, 120, 93, 116, 105, 92, 101, 88, 123, 100, 85, 101, 85, 120, 88, 106, 92, 85, 107,
            71, 111, 91, 88, 93, 85, 91, 81, 116, 66, 116, 85, 86, 94, 94, 83, 101, 105, 96, 90,
            77, 88, 102, 112, 80, 98, 76, 84, 75, 88, 64, 106, 56, 92, 71, 85, 79, 83, 74, 87, 75,
            86, 74, 80, 76, 84, 83, 83, 83, 84, 83, 86, 83, 82, 83, 83, 83, 83, 84, 84, 82, 84, 83,
        ];
        let (mut rate, mut now, mut base) = (Rate::default(), 0, 0);
        for (n, took) in TOOK.into_iter().enumerate() {
            now += took * 1000;
            let (moved, again) = rate.step(now - base, WANTED_120);
            assert!(
                again == (moved as f64 > 2.0 * WANTED_120) && (again || moved < 84_200),
                "pass {n} is told as {:.1} ms",
                moved as f64 / 1e4
            );
            base += moved;
        }
        assert!((now - base).abs() < 83_334);
    }

    #[test]
    fn at_120_every_step_is_a_120th() {
        // To the last count: the clock runs at 10 million a second.
        let (mut rate, mut base) = (Rate::default(), 0i64);
        for n in 1..=1200i64 {
            let (moved, again) = rate.step(n * 250_000 / 3 - base, WANTED_120);
            assert!(!again && (83_332..=83_334).contains(&moved), "{moved}");
            base += moved;
        }
    }

    #[test]
    fn nothing_runs_without_a_match() {
        let block = [0u64; 128];
        let places = Places {
            slot: 0,
            index: 0,
            match_ptr: 0x48,
            runs: 0xfb70,
            times: 0x200,
            start: 0x10,
            limited: 0,
            wanted: 0,
        };
        // SAFETY: large enough for what is read, and there is no clock and no match in it.
        assert!(unsafe { running(block.as_ptr().cast(), &places) }.is_none());
    }
}
