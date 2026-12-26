//! What happened to every picture: one entry when it is handed over, filled in by Metal's callbacks.
//!
//! The callbacks run on Metal's threads. They only take this log's own lock, for a few instructions, and never the turn.
use crate::analyze::{COLUMNS, EXTRA_COLUMNS, Row};
use hn_abi::services::FrameRecord;
use std::{
    collections::VecDeque,
    io::{self, Write},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// One picture. Times are seconds on the clock of [`now`](crate::now), and NaN until they are known.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// The game's own number for the picture.
    pub number: u64,
    /// How many different pictures there have been up to this one: it stands still when a number comes again.
    pub distinct: u64,
    pub game_step: u64,
    pub turn: Duration,
    pub encode: Duration,
    /// What the GPU worked on the game's own drawing, before the copy to the screen that `gpu_start` and `gpu_end` are
    /// about. NaN until it is known, or if nobody says.
    pub game_gpu_ms: f64,
    /// When the presenter had a drawable and went to work.
    pub wake: f64,
    pub drawable_wait_ms: f64,
    pub committed: f64,
    pub gpu_start: f64,
    pub gpu_end: f64,
    /// Metal's `presentedTime`. 0: never shown. NaN: macOS has not answered.
    pub presented: f64,
    pub drawable: u64,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            number: 0,
            distinct: 0,
            game_step: 0,
            turn: Duration::ZERO,
            encode: Duration::ZERO,
            game_gpu_ms: f64::NAN,
            wake: f64::NAN,
            drawable_wait_ms: f64::NAN,
            committed: f64::NAN,
            gpu_start: f64::NAN,
            gpu_end: f64::NAN,
            presented: f64::NAN,
            drawable: 0,
        }
    }
}

impl Entry {
    fn is_known(&self) -> bool {
        !self.gpu_end.is_nan() && !self.presented.is_nan()
    }
    /// From hand-over to light, in milliseconds. `None` if it never got there.
    pub fn latency_ms(&self) -> Option<f64> {
        (self.presented > 0.0).then_some((self.presented - self.committed) * 1e3)
    }
    /// The part the judge looks at.
    pub fn row(&self) -> Row {
        Row {
            frame: self.number,
            target_present: f64::NAN,
            committed: self.committed,
            gpu_start: self.gpu_start,
            gpu_end: self.gpu_end,
            presented: self.presented,
        }
    }
    pub fn record(&self) -> FrameRecord {
        let gpu = self.gpu_end - self.gpu_start;
        FrameRecord {
            number: self.number,
            game_step: self.game_step,
            turn: self.turn,
            encode: self.encode,
            gpu: Duration::try_from_secs_f64(gpu).unwrap_or_default(),
            presented_at: self.presented,
        }
    }
}

/// Totals since the start. They are not reset when entries are taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub handed_over: u64,
    /// Pictures with a number higher than any before.
    pub distinct: u64,
    /// macOS gave no drawable within a second, so the picture was dropped. Happens when the window is hidden.
    pub no_drawable: u64,
    pub gpu_errors: u64,
    /// Entries pushed out of the full log because nobody took them.
    pub forgotten: u64,
    /// Metal's words for the last graphics error.
    pub last_error: String,
}

#[derive(Default)]
struct Inner {
    entries: VecDeque<Entry>,
    /// The ticket of `entries[0]`.
    first: u64,
    highest: Option<u64>,
    counts: Counts,
}

pub struct FrameLog {
    inner: Mutex<Inner>,
    capacity: usize,
}

/// A picture this many hand-overs old whose fate is still unknown is given out as it is, so that one lost answer
/// does not hold up the rest for ever. Two seconds at 120 Hz.
const OVERDUE: usize = 240;

impl FrameLog {
    /// Room for `capacity` pictures. It never grows: a full log forgets the oldest and counts it.
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        let entries = VecDeque::with_capacity(capacity);
        Self {
            inner: Mutex::new(Inner {
                entries,
                ..Inner::default()
            }),
            capacity,
        }
    }
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a picture and returns the ticket its callbacks use.
    pub fn begin(&self, mut entry: Entry) -> u64 {
        let mut i = self.lock();
        if i.entries.len() == self.capacity {
            i.entries.pop_front();
            i.first += 1;
            i.counts.forgotten += 1;
        }
        i.counts.handed_over += 1;
        if i.highest.is_none_or(|h| entry.number > h) {
            i.highest = Some(entry.number);
            i.counts.distinct += 1;
        }
        entry.distinct = i.counts.distinct;
        i.entries.push_back(entry);
        i.first + i.entries.len() as u64 - 1
    }
    /// Fills in part of an entry. Nothing happens if it has been taken or forgotten.
    pub fn update(&self, ticket: u64, change: impl FnOnce(&mut Entry)) {
        let mut i = self.lock();
        let at = ticket
            .checked_sub(i.first)
            .and_then(|n| usize::try_from(n).ok());
        if let Some(entry) = at.and_then(|n| i.entries.get_mut(n)) {
            change(entry);
        }
    }
    /// The game's own drawing of a picture took the GPU this long. It is one of the last few.
    pub fn drawn(&self, number: u64, gpu: Duration) {
        let mut i = self.lock();
        let mut entries = i.entries.iter_mut().rev().take(16);
        if let Some(e) = entries.find(|e| e.number == number) {
            e.game_gpu_ms = gpu.as_secs_f64() * 1e3;
        }
    }
    pub(crate) fn count(&self, change: impl FnOnce(&mut Counts)) {
        change(&mut self.lock().counts);
    }
    pub(crate) fn new_errors(&self, told: u64) -> Option<(u64, String)> {
        let inner = self.lock();
        let counts = &inner.counts;
        (counts.gpu_errors > told).then(|| (counts.gpu_errors, counts.last_error.clone()))
    }
    pub fn counts(&self) -> Counts {
        self.lock().counts.clone()
    }

    /// Takes the pictures whose fate is known, oldest first, up to the first that is still under way.
    pub fn take(&self) -> Vec<Entry> {
        let mut i = self.lock();
        let len = i.entries.len();
        let ready = i
            .entries
            .iter()
            .enumerate()
            .take_while(|(n, e)| e.is_known() || len - n > OVERDUE)
            .count();
        i.first += ready as u64;
        i.entries.drain(..ready).collect()
    }
    /// Takes everything, also what macOS has not answered for. For the end of a run.
    pub fn take_all(&self) -> Vec<Entry> {
        let mut i = self.lock();
        i.first += i.entries.len() as u64;
        i.entries.drain(..).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columns {
    /// Exactly Step 0's, so that `step0-screen analyze`, the plan's judge for P2.4, can read the file.
    Step0,
    /// Step 0's, then game step, turn, encoding, hand-over to screen, the count of different pictures and the GPU's time
    /// for the game's own drawing.
    All,
}

/// Writes the frame log as text: `# key=value` lines, the column names, then a line per picture.
pub fn write_csv(
    out: &mut impl Write,
    meta: &[(String, String)],
    entries: &[Entry],
    columns: Columns,
) -> io::Result<()> {
    for (k, v) in meta {
        writeln!(out, "# {k}={}", v.replace('\n', " "))?;
    }
    write!(out, "{COLUMNS}")?;
    if columns == Columns::All {
        write!(out, ",{EXTRA_COLUMNS}")?;
    }
    writeln!(out)?;
    for e in entries {
        write!(
            out,
            "{},{:.9},NaN,NaN,{:.4},{:.9},{:.9},{:.9},{:.9},{}",
            e.number,
            e.wake,
            e.drawable_wait_ms,
            e.committed,
            e.gpu_start,
            e.gpu_end,
            e.presented,
            e.drawable
        )?;
        if columns == Columns::All {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            let latency = e.latency_ms().unwrap_or(f64::NAN);
            write!(
                out,
                ",{},{:.4},{:.4},{latency:.4},{},{:.4}",
                e.game_step,
                ms(e.turn),
                ms(e.encode),
                e.distinct,
                e.game_gpu_ms
            )?;
        }
        writeln!(out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze;

    fn known(number: u64) -> Entry {
        let t = 100.0 + number as f64 / 120.0;
        Entry {
            number,
            game_step: number / 2,
            turn: Duration::from_micros(4000),
            encode: Duration::from_micros(500),
            wake: t - 0.021,
            drawable_wait_ms: 7.5,
            committed: t - 0.02,
            gpu_start: t - 0.019,
            gpu_end: t - 0.018,
            presented: t,
            ..Entry::default()
        }
    }
    fn numbers(entries: &[Entry]) -> Vec<u64> {
        entries.iter().map(|e| e.number).collect()
    }

    #[test]
    fn pictures_come_out_in_order_and_only_when_their_fate_is_known() {
        let log = FrameLog::new(16);
        let tickets: Vec<u64> = (0..3)
            .map(|number| {
                log.begin(Entry {
                    number,
                    ..Entry::default()
                })
            })
            .collect();
        let shown = |t: u64, at: f64| log.update(t, |e| e.presented = at);
        let drawn = |t: u64| log.update(t, |e| (e.gpu_start, e.gpu_end) = (1.0, 1.5));
        // The second one is finished first.
        shown(tickets[1], 2.0);
        drawn(tickets[1]);
        assert!(log.take().is_empty());
        shown(tickets[0], 0.0);
        assert!(log.take().is_empty(), "the graphics time is still missing");
        drawn(tickets[0]);
        let out = log.take();
        assert_eq!(numbers(&out), [0, 1]);
        assert_eq!(
            (out[0].record().presented_at, out[1].record().presented_at),
            (0.0, 2.0)
        );
        assert_eq!(out[1].record().gpu, Duration::from_millis(500));
        // A late answer for a picture that is gone changes nothing.
        shown(tickets[0], 9.0);
        drawn(tickets[2]);
        shown(tickets[2], 3.0);
        assert_eq!(numbers(&log.take()), [2]);
        assert!(log.take().is_empty());
    }
    #[test]
    fn the_games_own_drawing_finds_its_picture() {
        let log = FrameLog::new(16);
        (1..4).for_each(|n| {
            log.begin(known(n));
        });
        log.drawn(2, Duration::from_micros(4250));
        log.drawn(9, Duration::from_micros(1)); // no such picture: nothing happens
        let times: Vec<f64> = log.take().iter().map(|e| e.game_gpu_ms).collect();
        assert!(times[0].is_nan() && times[2].is_nan());
        assert!((times[1] - 4.25).abs() < 1e-9);
    }
    #[test]
    fn a_lost_answer_does_not_hold_up_the_rest_for_ever() {
        let log = FrameLog::new(1000);
        log.begin(Entry::default());
        for n in 1..OVERDUE as u64 {
            log.begin(known(n));
        }
        assert!(log.take().is_empty());
        log.begin(known(OVERDUE as u64));
        let out = log.take();
        assert_eq!(out.len(), OVERDUE + 1);
        assert!(out[0].record().presented_at.is_nan(), "no made-up answer");
    }
    #[test]
    fn a_full_log_forgets_the_oldest_and_says_so() {
        let log = FrameLog::new(4);
        let first = log.begin(Entry::default());
        (1..6).for_each(|n| {
            log.begin(known(n));
        });
        log.update(first, |e| e.number = 99);
        assert_eq!(numbers(&log.take_all()), [2, 3, 4, 5]);
        let c = log.counts();
        assert_eq!((c.handed_over, c.distinct, c.forgotten), (6, 6, 2));
    }
    #[test]
    fn a_picture_shown_again_is_not_counted_as_different() {
        let log = FrameLog::new(16);
        for n in [7, 8, 8, 8, 9, 3, 10] {
            log.begin(known(n));
        }
        assert_eq!((log.counts().handed_over, log.counts().distinct), (7, 4));
        let distinct: Vec<u64> = log.take().iter().map(|e| e.distinct).collect();
        assert_eq!(distinct, [1, 2, 2, 2, 3, 3, 4]);
    }
    #[test]
    fn hand_over_to_screen() {
        assert!((known(5).latency_ms().unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(
            Entry {
                presented: 0.0,
                ..known(5)
            }
            .latency_ms(),
            None
        );
        assert_eq!(
            Entry {
                presented: f64::NAN,
                ..known(5)
            }
            .latency_ms(),
            None
        );
    }
    #[test]
    fn the_judge_reads_both_kinds_of_file() {
        let mut entries: Vec<Entry> = (0..1200).map(known).collect();
        entries[300].presented = 0.0;
        let meta = [
            ("hz", "120"),
            ("window_from", "101.004"),
            ("window_to", "109.004"),
            ("about", "two\nlines"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()));
        for (columns, header) in [
            (Columns::Step0, COLUMNS.to_owned()),
            (Columns::All, format!("{COLUMNS},{EXTRA_COLUMNS}")),
        ] {
            let mut file = Vec::new();
            write_csv(&mut file, &meta, &entries, columns).unwrap();
            let text = String::from_utf8(file).unwrap();
            assert_eq!(text.lines().nth(meta.len()), Some(header.as_str()));
            let run = analyze::parse(&text).unwrap();
            let s = run.summary().unwrap();
            assert_eq!(
                (s.refreshes, s.shown, s.missed, s.never_shown),
                (960, 959, 1, 1)
            );
            assert!(s.faults().is_empty());
            assert_eq!(run.meta["about"], "two lines");
        }
    }
}
