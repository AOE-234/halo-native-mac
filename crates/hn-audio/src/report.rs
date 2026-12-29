//! What the mixer costs. Every pass is one entry: how long the turn was held, and how much of that was the game's own
//! effects (the converted Waves files). And what the game gave to be heard, for each way into the speakers.
use std::{
    fmt,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, AtomicU64, Ordering::*},
    },
    time::Duration,
};

/// Passes in a second. XAudio2's own number; the game's submix rates depend on it.
pub const PASSES_A_SECOND: u32 = 100;
/// Twenty minutes of passes. Older ones are dropped.
const KEPT: usize = 20 * 60 * PASSES_A_SECOND as usize;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct Stats {
    /// Times the output ran out of sound.
    pub gaps: AtomicU64,
    /// Nanoseconds in all passes ever.
    pub mixed: AtomicU64,
    /// Frames that the game wrote, and the bits of the loudest sample in them. Counted before anything is muted.
    frames: AtomicU64,
    loudest: AtomicU32,
    kept: Mutex<Kept>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            passes: Vec::with_capacity(KEPT),
            oldest: 0,
            longest: 0,
            total: 0,
        }
    }
}
struct Kept {
    /// Turn and effects, in nanoseconds.
    passes: Vec<(u32, u32)>,
    oldest: usize,
    longest: u64,
    total: u64,
}

/// How a set of times is spread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spread {
    pub median: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub p999: Duration,
    pub longest: Duration,
    pub total: Duration,
}

impl Spread {
    /// `times` in nanoseconds.
    pub fn of(mut times: Vec<u64>) -> Self {
        times.sort_unstable();
        // The smallest time that at least this share of all times does not exceed.
        let at = |share: f64| {
            let place = (share * times.len() as f64).ceil() as usize;
            Duration::from_nanos(times.get(place.max(1) - 1).copied().unwrap_or(0))
        };
        Self {
            median: at(0.5),
            p95: at(0.95),
            p99: at(0.99),
            p999: at(0.999),
            longest: at(1.0),
            total: Duration::from_nanos(times.iter().sum()),
        }
    }
}

/// The turn's bill for sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnReport {
    pub passes: usize,
    /// The turn, held for a whole pass.
    pub turn: Spread,
    /// The part of it spent in the game's own effects.
    pub effects: Spread,
}

impl TurnReport {
    /// Average for one 60-a-second game step: the whole turn, and the effects in it.
    pub fn per_game_step(&self) -> (Duration, Duration) {
        let share = |total: Duration| {
            total.mul_f64(f64::from(PASSES_A_SECOND) / 60.0 / self.passes.max(1) as f64)
        };
        (share(self.turn.total), share(self.effects.total))
    }
}

/// What the game gave to one way into the speakers. The same in a muted run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    pub way: &'static str,
    pub frames: u64,
    /// 1 is full level. 0: every sample was silence.
    pub loudest: f32,
    pub gaps: u64,
}
/// `checks/lib/common.zsh` reads this.
impl fmt::Display for Heard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            way,
            frames,
            loudest,
            gaps,
        } = self;
        write!(
            f,
            "{way}: {frames} frames, loudest {loudest:.4}, {gaps} gaps"
        )
    }
}
/// Pieces of sound in which an effect of the game left a sample that is no number.
pub static NOT_NUMBERS: AtomicU64 = AtomicU64::new(0);
static WAYS: Mutex<Vec<(&'static str, Arc<Stats>)>> = Mutex::new(Vec::new());
/// The counters of the way with this name, which is new or was there before.
pub fn way(name: &'static str) -> Arc<Stats> {
    let mut ways = lock(&WAYS);
    if let Some((_, stats)) = ways.iter().find(|(n, _)| *n == name) {
        return stats.clone();
    }
    let stats = Arc::<Stats>::default();
    ways.push((name, stats.clone()));
    stats
}
/// Every way there was, in the order in which the game opened them.
pub fn heard() -> Vec<Heard> {
    let ways = lock(&WAYS);
    ways.iter().map(|(way, stats)| stats.heard(way)).collect()
}

impl Stats {
    pub(crate) fn wrote(&self, count: u64, frames: &[f32]) {
        let loudest = frames.iter().fold(0.0f32, |most, s| most.max(s.abs()));
        self.frames.fetch_add(count, Relaxed);
        // The bits of positive numbers are in the order of the numbers.
        self.loudest.fetch_max(loudest.to_bits(), Relaxed);
    }
    fn heard(&self, way: &'static str) -> Heard {
        Heard {
            way,
            frames: self.frames.load(Relaxed),
            loudest: f32::from_bits(self.loudest.load(Relaxed)),
            gaps: self.gaps.load(Relaxed),
        }
    }

    pub(crate) fn pass(&self, turn: u64, effects: u64) {
        self.mixed.fetch_add(turn, Relaxed);
        let mut kept = lock(&self.kept);
        kept.longest = kept.longest.max(turn);
        kept.total += turn;
        let short = |ns: u64| u32::try_from(ns).unwrap_or(u32::MAX);
        let entry = (short(turn), short(effects));
        if kept.passes.len() < KEPT {
            kept.passes.push(entry);
        } else {
            let oldest = kept.oldest;
            kept.passes[oldest] = entry;
            kept.oldest = (oldest + 1) % KEPT;
        }
    }

    pub fn take_mix_time(&self) -> (Duration, Duration) {
        let mut kept = lock(&self.kept);
        let take = |ns: &mut u64| Duration::from_nanos(std::mem::take(ns));
        (take(&mut kept.longest), take(&mut kept.total))
    }

    pub fn take_report(&self) -> TurnReport {
        let spare = Vec::with_capacity(KEPT);
        let passes = {
            let mut kept = lock(&self.kept);
            kept.oldest = 0;
            std::mem::replace(&mut kept.passes, spare)
        };
        TurnReport {
            passes: passes.len(),
            turn: Spread::of(passes.iter().map(|p| u64::from(p.0)).collect()),
            effects: Spread::of(passes.iter().map(|p| u64::from(p.1)).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_counts_what_the_game_gave_it() {
        let (silent, loud) = (way("a silent way"), way("a loud way"));
        let ring = |stats| crate::ring::Ring::new(2, 48_000, 0, stats);
        assert!(ring(silent).push(&[0.0; 960]));
        let loud = ring(loud);
        assert!(loud.push(&[0.25, -0.75, f32::NAN, 0.5]));
        assert!(loud.push(&[0.1; 2]));
        assert!(
            !loud.push(&vec![1.0; 1 << 17]),
            "no room, so nothing was given"
        );
        let heard: Vec<String> = heard().iter().map(Heard::to_string).collect();
        assert!(heard.contains(&"a silent way: 480 frames, loudest 0.0000, 0 gaps".into()));
        assert!(heard.contains(&"a loud way: 3 frames, loudest 0.7500, 0 gaps".into()));
        assert!(Arc::ptr_eq(&way("a loud way"), &way("a loud way")));
    }

    #[test]
    fn a_report_counts_every_pass_once() {
        let stats = Stats::default();
        for i in 1..=1000 {
            stats.pass(i * 1000, i * 100);
        }
        let us = Duration::from_micros;
        assert_eq!(stats.take_mix_time(), (us(1000), us(500_500)));
        assert_eq!(stats.take_mix_time(), Default::default());
        let report = stats.take_report();
        assert_eq!(report.passes, 1000);
        assert_eq!((report.turn.median, report.turn.p99), (us(500), us(990)));
        assert_eq!((report.turn.p999, report.turn.longest), (us(999), us(1000)));
        assert_eq!(report.effects.longest, us(100));
        let (turn, effects) = report.per_game_step();
        assert_eq!((turn.as_nanos(), effects.as_nanos()), (834_167, 83_417));
        assert_eq!(stats.take_report(), TurnReport::default());
    }
}
