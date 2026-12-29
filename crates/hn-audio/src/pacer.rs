//! When the next pass is due.
//!
//! XAudio2 works in passes of 10 ms, and the game learns from them how far its sounds are. So the passes keep to an even
//! grid on the Mac's own clock instead of following the output's callbacks, which come every 10.67 ms or whatever the
//! device likes. The grid follows the device's clock, which is never exactly the Mac's, by at most 2%.
use crate::ring::{Reading, Ring};

/// Ten milliseconds, in nanoseconds.
pub const PASS: u64 = 1_000_000_000 / crate::report::PASSES_A_SECOND as u64;
/// If the mixer is later than this it does not catch up: the Mac slept, or a map was loading without giving up the turn.
const TOO_LATE: u64 = 10 * PASS;
/// How much of the distance to the device's clock one pass makes up, and the most it may.
const FOLLOW: f64 = 0.02;
const MOST: f64 = 0.02 * PASS as f64;

#[derive(Debug)]
pub struct Pacer {
    due: u64,
    /// Sound that is ahead of the device when a pass is due, in nanoseconds, as it was when playing began, but never less
    /// than the ring waits for.
    ahead: Option<f64>,
}

impl Pacer {
    /// The first pass is due now.
    pub fn new(now: u64) -> Self {
        Self {
            due: now,
            ahead: None,
        }
    }

    /// The moment of the next pass, on the clock of [`now`](crate::clock::now).
    pub fn due(&self) -> u64 {
        self.due
    }

    /// Call after each pass; `now` is when it was done.
    pub fn passed(&mut self, now: u64, ring: &Ring) {
        self.due += PASS;
        if now.saturating_sub(self.due) > TOO_LATE {
            *self = Self::new(now);
            return;
        }
        // Without a device that asks for sound the grid goes on by itself.
        let recent = |r: &Reading| self.due.saturating_sub(r.at) < TOO_LATE;
        let Some(reading) = ring.reading().filter(recent) else {
            return;
        };
        // Reckoned at the moment the next pass is due, not at `now`, so a late pass does not move the grid.
        let a_frame = 1e9 / f64::from(ring.rate());
        let unread = (ring.written() - reading.frames) as f64 * a_frame;
        let ahead = unread - (self.due as f64 - reading.at as f64);
        // After a pass that was far too late there is less than usual, and it must not stay so for the rest of the match.
        let least = ring.prefill() as f64 * a_frame;
        let aim = *self.ahead.get_or_insert(ahead.max(least));
        let step = ((ahead - aim) * FOLLOW).clamp(-MOST, MOST);
        self.due = self.due.saturating_add_signed(step as i64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Stats;
    use std::sync::{Arc, atomic::Ordering::Relaxed};

    /// Runs `seconds` with a device whose clock is off by `drift`, calling for 512 frames at a time. `late` makes a pass
    /// late. Gives the furthest any pass was from an ideal grid that has the device's speed, after the first second, in
    /// nanoseconds, then the gaps, and the sound left waiting at most.
    fn run(seconds: u64, drift: f64, late: impl Fn(u64) -> u64) -> (f64, u64, u64) {
        let (furthest, gaps, waiting) = run_away(seconds, drift, late, |_| false);
        (furthest, gaps, waiting.into_iter().max().unwrap_or(0))
    }
    /// The device does not call while it is `away`, by its number of the call. Gives the sound left waiting after every
    /// pass.
    fn run_away(
        seconds: u64,
        drift: f64,
        late: impl Fn(u64) -> u64,
        away: impl Fn(u64) -> bool,
    ) -> (f64, u64, Vec<u64>) {
        let stats = Arc::new(Stats::default());
        let ring = Ring::new(2, 48_000, 1952, stats.clone());
        let start = 1_000_000_000u64;
        let mut pacer = Pacer::new(start);
        let callback =
            |n: u64| start as f64 + 3e6 + n as f64 * 512.0 / 48_000.0 * 1e9 * (1.0 - drift);
        let (mut n, mut pass) = (0, 0);
        let (mut furthest, mut waiting) = (0.0f64, Vec::new());
        let mut base = None;
        let mut out = [0.0; 1024];
        let mut free_at = 0;
        while pacer.due() < start + seconds * 1_000_000_000 {
            let mix_at = pacer.due().max(free_at) + late(pass);
            while callback(n) < mix_at as f64 {
                if !away(n) {
                    ring.render(&mut out, 2, callback(n) as u64);
                }
                n += 1;
            }
            if pass > 100 {
                let ideal = |p: u64| p as f64 * PASS as f64 * (1.0 - drift);
                let offset = pacer.due() as f64 - ideal(pass);
                furthest = furthest.max((offset - *base.get_or_insert(offset)).abs());
            }
            // Full only while the device is away, and then the newest sound is lost.
            assert!(ring.push(&[0.0; 960]) || away(n.saturating_sub(1)));
            waiting.push(ring.waiting());
            pass += 1;
            free_at = mix_at + 50_000;
            pacer.passed(free_at, &ring);
        }
        (furthest, stats.gaps.load(Relaxed), waiting)
    }

    #[test]
    fn with_a_true_clock_the_grid_never_moves() {
        let (furthest, gaps, _) = run(60, 0.0, |pass| (pass % 7) * 300_000);
        assert!(furthest < 100.0, "{furthest} ns off");
        assert_eq!(gaps, 0);
    }

    #[test]
    fn a_device_that_runs_fast_or_slow_is_followed_for_ten_minutes() {
        for drift in [2e-4, -2e-4] {
            let (furthest, gaps, most) = run(600, drift, |_| 0);
            assert!(furthest < 1e6, "{furthest} ns off at {drift}");
            assert_eq!(gaps, 0);
            assert!(most < 1952 + 2 * 480, "{most} frames waiting at {drift}");
        }
    }

    /// R21-01: headphones change (a second without calls), and a pass is late as well, because a map loads.
    #[test]
    fn sound_is_not_late_after_the_device_was_away() {
        // Calls 940 to 1033 are the eleventh second.
        let away = |n: u64| (940..1034).contains(&n);
        for late in [0, 150_000_000, 200_000_000] {
            let stall = |pass: u64| if pass == 1050 { late } else { 0 };
            let (_, _, waiting) = run_away(40, 0.0, stall, away);
            let usual = waiting[900..930].iter().max().unwrap();
            // Half a second after the device is back, and for the rest of the match.
            for (pass, frames) in waiting.iter().enumerate().skip(1200) {
                assert!(
                    *frames <= usual + 240,
                    "{frames} frames wait at pass {pass}, usually {usual}; {late} ns late"
                );
            }
            // As much in hand against a late pass as before, too.
            let end = waiting[waiting.len() - 30..].iter().max().unwrap();
            assert!(
                usual.abs_diff(*end) <= 240 + 480,
                "{end} at the end, {usual} before"
            );
        }
    }

    #[test]
    fn a_short_stall_is_caught_up_and_a_long_one_is_let_go() {
        let stall = |ns: u64| move |pass: u64| if pass == 300 { ns } else { 0 };
        let (_, gaps, most) = run(20, 0.0, stall(15_000_000));
        assert_eq!(gaps, 0, "15 ms is within what is kept waiting");
        assert!(most < 1952 + 3 * 480);
        let (_, gaps, _) = run(20, 0.0, stall(500_000_000));
        assert_eq!(gaps, 1);
    }
}
