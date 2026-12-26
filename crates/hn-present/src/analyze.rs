//! Turns one frame log into numbers, and says when not to believe them. Works only from the file, so old runs can be
//! judged again.
//!
//! Step 0's judge (`tools/step0-screen/src/analyze.rs`) as repaired in `1df7f66` and passed in review 04r2. The rules are
//! unchanged and must stay the same as there; only reading extra columns and printing to a writer are new.
use std::{collections::BTreeMap, fs, io::Write, path::Path};

pub const COLUMNS: &str = "frame,wake,target,target_present,drawable_wait_ms,committed,gpu_start,gpu_end,presented,drawable_id";
/// What our own logs may have after those (`framelog::Columns::All`). Not looked at here.
pub const EXTRA_COLUMNS: &str = "game_step,turn_ms,encode_ms,latency_ms,distinct,game_gpu_ms";
/// The same before 25 December 2026, so that old logs can still be judged.
const OLD_EXTRA_COLUMNS: &str = "game_step,turn_ms,encode_ms,latency_ms,distinct";

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub frame: u64,
    pub target_present: f64,
    pub committed: f64,
    pub gpu_start: f64,
    pub gpu_end: f64,
    /// Seconds on the host clock. 0 = macOS says it was never shown. NaN = macOS never answered.
    pub presented: f64,
}

#[derive(Debug, Default)]
pub struct Summary {
    pub period_ms: f64,
    pub refreshes: u64,
    pub shown: u64,
    pub missed: u64,
    pub gaps: u64,
    pub longest_miss: u64,
    pub never_shown: u64,
    pub no_answer: u64,
    /// Refreshes that fit in the window, to compare with `refreshes`.
    pub expected: u64,
    /// The next five are looked for in the whole file, in the order it was written.
    pub frame_repeated: u64,
    pub frame_backward: u64,
    pub time_repeated: u64,
    pub time_backward: u64,
    /// A time that cannot be one: negative or infinite on screen, or not a number at hand-over.
    pub bad_time: u64,
    /// Rows up to the window's end where macOS never answered.
    pub unanswered: u64,
    /// Two pictures less than half a refresh apart, which one screen cannot show.
    pub under_half: u64,
    pub interval_ms: Vec<f64>,
    pub latency_ms: Vec<f64>,
    pub late_vs_target: u64,
    pub gpu_ms: Vec<f64>,
}

impl Summary {
    /// Why these numbers must not be believed. Empty for a sound run. Missed refreshes alone are a
    /// result, not a fault, and so is a picture macOS says it never showed (`presented` = 0).
    pub fn faults(&self) -> Vec<String> {
        let mut why = Vec::new();
        for (n, what) in [
            (self.frame_repeated, "repeated frame numbers"),
            (self.frame_backward, "frame numbers going backward"),
            (self.time_repeated, "pictures with the same screen time"),
            (self.time_backward, "screen times going backward"),
            (self.bad_time, "impossible times"),
            (self.unanswered, "pictures macOS never answered for"),
            (self.under_half, "pictures less than half a refresh apart"),
        ] {
            if n > 0 {
                why.push(format!("{n} {what}"));
            }
        }
        let typical = pct(&self.interval_ms, 50.0) / self.period_ms;
        if !(0.75..=1.5).contains(&typical) {
            why.push(format!("pictures are typically {typical:.2} refreshes apart, so this is not the stated screen rate"));
        }
        if self.shown.saturating_mul(2) <= self.refreshes {
            why.push(format!(
                "only {} pictures in {} refreshes",
                self.shown, self.refreshes
            ));
        }
        // A picture on each edge of the window can move the count by one, a miss there by one more.
        if self.refreshes.abs_diff(self.expected) > 2 {
            why.push(format!(
                "{} refreshes seen where the window holds {}",
                self.refreshes, self.expected
            ));
        }
        why
    }
}

pub fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    // Nearest rank: always a value that was really measured.
    sorted[((p / 100.0 * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}

/// Judges the window from `from` to `to` (host seconds). `hz` is what macOS says the screen runs at.
/// An error means there is nothing to measure. Otherwise ask `Summary::faults` before using the numbers.
pub fn summarize(rows: &[Row], from: f64, to: f64, hz: f64) -> Result<Summary, String> {
    let nominal = 1.0 / hz;
    if !(hz.is_finite() && hz > 0.0 && nominal.is_finite()) {
        return Err(format!("hz={hz} is not a screen rate"));
    }
    if !(from.is_finite() && to.is_finite() && from < to) {
        return Err(format!(
            "the window from {from} to {to} is not a stretch of time"
        ));
    }
    let mut shown: Vec<&Row> = rows
        .iter()
        .filter(|r| r.presented.is_finite() && r.presented > 0.0)
        .collect();
    // Before sorting, which would hide it.
    let time_backward = shown
        .windows(2)
        .filter(|w| w[1].presented < w[0].presented)
        .count() as u64;
    shown.sort_by(|a, b| a.presented.total_cmp(&b.presented));
    if !shown.iter().any(|r| r.presented <= from) || !shown.iter().any(|r| r.presented >= to) {
        return Err(
            "no picture before the window or none after it: the run does not cover its window"
                .into(),
        );
    }
    let mut close: Vec<f64> = shown
        .windows(2)
        .map(|w| w[1].presented - w[0].presented)
        .filter(|d| (d / nominal - 1.0).abs() < 0.02)
        .collect();
    close.sort_by(f64::total_cmp);
    let period = if close.is_empty() {
        nominal
    } else {
        pct(&close, 50.0)
    };
    let mut s = Summary {
        period_ms: period * 1e3,
        expected: ((to - from) / period).round() as u64,
        time_backward,
        ..Default::default()
    };
    for w in rows.windows(2) {
        s.frame_repeated += u64::from(w[1].frame == w[0].frame);
        s.frame_backward += u64::from(w[1].frame < w[0].frame);
    }
    s.time_repeated = shown
        .windows(2)
        .filter(|w| w[1].presented == w[0].presented)
        .count() as u64;
    for r in rows {
        s.bad_time +=
            u64::from(r.presented < 0.0 || r.presented.is_infinite() || !r.committed.is_finite());
        s.unanswered +=
            u64::from(r.presented.is_nan() && (r.committed.is_nan() || r.committed <= to));
    }
    for w in shown.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.presented <= from || b.presented > to {
            continue;
        }
        let gap = b.presented - a.presented;
        s.shown += 1;
        s.interval_ms.push(gap * 1e3);
        s.refreshes = s
            .refreshes
            .saturating_add(((gap / period).round() as u64).max(1));
        if gap > 1.5 * period {
            let n = (gap / period).round() as u64 - 1;
            s.missed = s.missed.saturating_add(n);
            s.gaps += 1;
            s.longest_miss = s.longest_miss.max(n);
        }
        s.under_half += u64::from(gap < 0.5 * period);
        s.latency_ms.push((b.presented - b.committed) * 1e3);
        s.late_vs_target +=
            u64::from(b.target_present > 0.0 && b.presented - b.target_present > 0.5 * period);
        if b.gpu_end > b.gpu_start {
            s.gpu_ms.push((b.gpu_end - b.gpu_start) * 1e3);
        }
    }
    if s.shown == 0 {
        return Err("no picture inside the window".into());
    }
    for r in rows
        .iter()
        .filter(|r| r.committed > from && r.committed <= to)
    {
        s.never_shown += u64::from(r.presented == 0.0);
        s.no_answer += u64::from(r.presented.is_nan());
    }
    for v in [&mut s.interval_ms, &mut s.latency_ms, &mut s.gpu_ms] {
        v.sort_by(f64::total_cmp);
    }
    Ok(s)
}

pub struct Run {
    pub meta: BTreeMap<String, String>,
    pub rows: Vec<Row>,
}

pub fn read(path: &Path) -> Result<Run, String> {
    parse(&fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

pub fn parse(text: &str) -> Result<Run, String> {
    // `width` is 0 until the line with the column names.
    let (mut meta, mut rows, mut width) = (BTreeMap::new(), Vec::new(), 0);
    for line in text.lines() {
        if let Some(m) = line.strip_prefix("# ") {
            let (k, v) = m
                .split_once('=')
                .ok_or_else(|| format!("bad header line: {line}"))?;
            meta.insert(k.to_owned(), v.to_owned());
        } else if width == 0 {
            let extra = line.strip_prefix(COLUMNS).and_then(|l| l.strip_prefix(','));
            if line != COLUMNS && ![Some(EXTRA_COLUMNS), Some(OLD_EXTRA_COLUMNS)].contains(&extra) {
                return Err(format!("unexpected columns: {line}"));
            }
            width = line.split(',').count();
        } else {
            let f: Vec<f64> = line
                .split(',')
                .map(|x| x.parse().map_err(|_| format!("bad number in: {line}")))
                .collect::<Result<_, _>>()?;
            if f.len() != width {
                return Err(format!("bad row: {line}"));
            }
            if !(f[0] >= 0.0 && f[0].fract() == 0.0 && f[0] < 9e15) {
                return Err(format!("bad frame number in: {line}"));
            }
            rows.push(Row {
                frame: f[0] as u64,
                target_present: f[3],
                committed: f[5],
                gpu_start: f[6],
                gpu_end: f[7],
                presented: f[8],
            });
        }
    }
    Ok(Run { meta, rows })
}

impl Run {
    fn num(&self, key: &str) -> Result<f64, String> {
        self.meta
            .get(key)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("no {key} in the file"))
    }
    pub fn summary(&self) -> Result<Summary, String> {
        summarize(
            &self.rows,
            self.num("window_from")?,
            self.num("window_to")?,
            self.num("hz")?,
        )
    }
}

fn join(mut all: Vec<f64>, more: &[f64]) -> Vec<f64> {
    all.extend_from_slice(more);
    all.sort_by(f64::total_cmp);
    all
}

/// Prints a table with one line per run, then one line per mode with its runs put together.
/// Runs that were cut short, never fully visible or not to be believed are listed with the reason
/// and left out of the mode lines. Any such run makes the whole call an error, after all is printed.
pub fn table(paths: &[String], out: &mut impl Write) -> Result<(), String> {
    let lost = |e: std::io::Error| format!("could not write the table: {e}");
    writeln!(out, "mode | run | refreshes | missed | gaps | longest | never shown | no answer | interval p50/p95/p99/max ms | hand-over to screen p50/p99 ms | late vs target | gpu p50/max ms | frame number same/back | screen time same/back | under half a refresh").map_err(lost)?;
    writeln!(out, "--- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- | ---: | --- | ---: | ---: | ---:").map_err(lost)?;
    let mut modes: BTreeMap<String, (u32, Summary)> = BTreeMap::new();
    let mut unusable = 0;
    for p in paths {
        let name = Path::new(p)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (mut mode, mut why, mut good) = (String::new(), Vec::new(), None);
        match read(Path::new(p)) {
            Ok(run) => {
                mode = run.meta.get("mode").cloned().unwrap_or_default();
                if run.meta.get("valid").map(String::as_str) != Some("yes") {
                    why.push(
                        run.meta
                            .get("why_invalid")
                            .cloned()
                            .unwrap_or_else(|| "not marked valid".into()),
                    );
                }
                match run.summary() {
                    Ok(s) => {
                        why.extend(s.faults());
                        line(
                            out,
                            &mode,
                            &if why.is_empty() {
                                name.clone()
                            } else {
                                format!("{name} (NOT COUNTED)")
                            },
                            &s,
                        )
                        .map_err(lost)?;
                        good = Some(s);
                    }
                    Err(e) => why.push(e),
                }
            }
            Err(e) => why.push(e),
        }
        if !why.is_empty() {
            unusable += 1;
            writeln!(out, "{mode} | {name} | NOT COUNTED: {}", why.join("; ")).map_err(lost)?;
        } else if let Some(s) = good {
            let (n, all) = modes.entry(mode).or_default();
            *n += 1;
            all.period_ms = s.period_ms;
            all.refreshes += s.refreshes;
            all.shown += s.shown;
            all.missed += s.missed;
            all.gaps += s.gaps;
            all.longest_miss = all.longest_miss.max(s.longest_miss);
            all.never_shown += s.never_shown;
            all.no_answer += s.no_answer;
            all.late_vs_target += s.late_vs_target;
            all.interval_ms = join(std::mem::take(&mut all.interval_ms), &s.interval_ms);
            all.latency_ms = join(std::mem::take(&mut all.latency_ms), &s.latency_ms);
            all.gpu_ms = join(std::mem::take(&mut all.gpu_ms), &s.gpu_ms);
            // The fault counts need no adding up: a run with any is not counted.
        }
    }
    writeln!(out).map_err(lost)?;
    for (mode, (n, s)) in &modes {
        line(out, mode, &format!("all {n}"), s).map_err(lost)?;
    }
    writeln!(out, "\n{unusable} of {} runs not counted", paths.len()).map_err(lost)?;
    if unusable > 0 {
        Err(format!(
            "{unusable} of {} runs not counted, see the reasons in the table",
            paths.len()
        ))
    } else {
        Ok(())
    }
}

pub fn line(out: &mut impl Write, mode: &str, name: &str, s: &Summary) -> std::io::Result<()> {
    writeln!(
        out,
        "{mode} | {name} | {} | {} | {} | {} | {} | {} | {:.3}/{:.3}/{:.3}/{:.3} | {:.2}/{:.2} | {} | {:.2}/{:.2} | {}/{} | {}/{} | {}",
        s.refreshes,
        s.missed,
        s.gaps,
        s.longest_miss,
        s.never_shown,
        s.no_answer,
        pct(&s.interval_ms, 50.0),
        pct(&s.interval_ms, 95.0),
        pct(&s.interval_ms, 99.0),
        pct(&s.interval_ms, 100.0),
        pct(&s.latency_ms, 50.0),
        pct(&s.latency_ms, 99.0),
        s.late_vs_target,
        pct(&s.gpu_ms, 50.0),
        pct(&s.gpu_ms, 100.0),
        s.frame_repeated,
        s.frame_backward,
        s.time_repeated,
        s.time_backward,
        s.under_half,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: f64 = 1.0 / 120.0;

    fn rows(skip: &[u64]) -> Vec<Row> {
        (0..1200u64)
            .map(|i| {
                let t = 100.0 + i as f64 * P;
                Row {
                    frame: i,
                    target_present: t,
                    committed: t - 0.02,
                    gpu_start: t - 0.019,
                    gpu_end: t - 0.018,
                    presented: if skip.contains(&i) { 0.0 } else { t },
                }
            })
            .collect()
    }
    fn judge(r: &[Row]) -> Summary {
        summarize(r, 101.0 + P / 2.0, 109.0 + P / 2.0, 120.0).unwrap()
    }

    #[test]
    fn a_perfect_run_misses_nothing() {
        let s = judge(&rows(&[]));
        assert_eq!(
            (
                s.refreshes,
                s.shown,
                s.missed,
                s.longest_miss,
                s.never_shown
            ),
            (960, 960, 0, 0, 0)
        );
    }
    #[test]
    fn single_and_double_misses_are_counted_apart() {
        let s = judge(&rows(&[300, 500, 501]));
        assert_eq!(
            (
                s.refreshes,
                s.shown,
                s.missed,
                s.gaps,
                s.longest_miss,
                s.never_shown
            ),
            (960, 957, 3, 2, 2, 3)
        );
    }
    #[test]
    fn half_speed_is_not_taken_for_a_slower_screen() {
        let odd: Vec<u64> = (0..1200).filter(|i| i % 2 == 1).collect();
        let s = judge(&rows(&odd));
        assert_eq!((s.missed, s.longest_miss), (480, 1));
    }
    #[test]
    fn misses_outside_the_window_do_not_count() {
        assert_eq!(judge(&rows(&[5, 1190])).missed, 0);
    }
    #[test]
    fn a_run_that_stops_early_is_refused() {
        assert!(summarize(&rows(&[])[..600], 101.0, 109.0, 120.0).is_err());
    }
    #[test]
    fn an_unanswered_frame_is_not_called_shown() {
        let mut r = rows(&[]);
        r[400].presented = f64::NAN;
        let s = judge(&r);
        assert_eq!((s.missed, s.no_answer, s.never_shown), (1, 1, 0));
        assert_eq!(s.faults(), ["1 pictures macOS never answered for"]);
    }
    #[test]
    fn missed_refreshes_alone_are_a_result_and_not_a_fault() {
        assert!(judge(&rows(&[])).faults().is_empty());
        assert!(judge(&rows(&[300, 500, 501])).faults().is_empty());
        // Drawing twice per refresh, where macOS drops every other picture, still fills every refresh.
        let mut twice = Vec::new();
        for r in rows(&[]) {
            twice.push(Row {
                frame: r.frame * 2,
                ..r
            });
            twice.push(Row {
                frame: r.frame * 2 + 1,
                presented: 0.0,
                ..r
            });
        }
        let s = judge(&twice);
        assert_eq!((s.missed, s.never_shown, s.faults().len()), (0, 960, 0));
    }
    #[test]
    fn a_frozen_frame_number_is_a_fault() {
        let mut r = rows(&[]);
        r.iter_mut().for_each(|r| r.frame = 42);
        let s = judge(&r);
        assert_eq!(
            (
                s.missed,
                s.frame_repeated,
                s.frame_backward,
                s.faults().len()
            ),
            (0, 1199, 0, 1)
        );
    }
    #[test]
    fn one_repeated_or_backward_frame_number_is_a_fault() {
        let mut r = rows(&[]);
        r[400].frame = 399;
        let s = judge(&r);
        assert_eq!(
            (s.frame_repeated, s.frame_backward, s.faults().len()),
            (1, 0, 1)
        );
        r[400].frame = 398;
        let s = judge(&r);
        assert_eq!(
            (s.frame_repeated, s.frame_backward, s.faults().len()),
            (0, 1, 1)
        );
    }
    #[test]
    fn swapped_screen_times_are_a_fault() {
        let mut r = rows(&[]);
        (r[400].presented, r[401].presented) = (r[401].presented, r[400].presented);
        let s = judge(&r);
        assert_eq!((s.missed, s.time_backward, s.faults().len()), (0, 1, 1));
    }
    #[test]
    fn the_same_screen_time_twice_is_a_fault() {
        let mut r = rows(&[]);
        r[401].presented = r[400].presented;
        let s = judge(&r);
        assert_eq!((s.time_repeated, s.under_half), (1, 1));
        assert!(!s.faults().is_empty());
    }
    #[test]
    fn impossible_times_are_a_fault() {
        for bad in [-1.0, f64::INFINITY, f64::NEG_INFINITY] {
            let mut r = rows(&[]);
            r[400].presented = bad;
            assert_eq!(judge(&r).bad_time, 1, "{bad}");
            assert_eq!(judge(&r).faults(), ["1 impossible times"], "{bad}");
        }
        let mut r = rows(&[]);
        r[400].committed = f64::NAN;
        assert_eq!(judge(&r).faults(), ["1 impossible times"]);
    }
    #[test]
    fn an_infinite_time_does_not_stand_in_for_the_picture_after_the_window() {
        let mut r = rows(&[]);
        r.truncate(600);
        r[599].presented = f64::INFINITY;
        assert!(summarize(&r, 101.0, 109.0, 120.0).is_err());
    }
    #[test]
    fn pictures_under_half_a_refresh_apart_are_a_fault() {
        let mut r = rows(&[]);
        r[401].presented = r[400].presented + 0.4 * P;
        let s = judge(&r);
        assert_eq!((s.under_half, s.time_backward, s.faults().len()), (1, 0, 1));
    }
    #[test]
    fn sixty_hz_called_120_is_a_fault_plain_or_padded() {
        let odd: Vec<u64> = (0..1200).filter(|i| i % 2 == 1).collect();
        assert!(!judge(&rows(&odd)).faults().is_empty());
        // Two pictures 1 ms apart at each 60 Hz refresh: the right number of pictures, wrongly spaced.
        let mut r = rows(&[]);
        for i in (1..1200).step_by(2) {
            r[i].presented = r[i - 1].presented + 0.001;
        }
        let s = judge(&r);
        assert_eq!((s.under_half, s.shown), (480, 960));
        assert!(!s.faults().is_empty());
    }
    #[test]
    fn a_wrong_but_possible_rate_is_a_fault() {
        for hz in [1.0, 60.0, 240.0, 1e300] {
            assert!(
                !summarize(&rows(&[]), 101.0, 109.0, hz)
                    .unwrap()
                    .faults()
                    .is_empty(),
                "{hz}"
            );
        }
    }
    #[test]
    fn a_rate_that_is_none_is_refused() {
        for hz in [
            0.0,
            -0.0,
            -120.0,
            1e-320,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(
                summarize(&rows(&[]), 101.0, 109.0, hz)
                    .unwrap_err()
                    .contains("not a screen rate"),
                "{hz}"
            );
        }
    }
    #[test]
    fn a_window_that_is_none_is_refused() {
        for (from, to) in [
            (109.0, 101.0),
            (105.0, 105.0),
            (f64::NAN, 109.0),
            (101.0, f64::NAN),
            (f64::NEG_INFINITY, 109.0),
            (101.0, f64::INFINITY),
        ] {
            assert!(
                summarize(&rows(&[]), from, to, 120.0)
                    .unwrap_err()
                    .contains("not a stretch of time"),
                "{from} {to}"
            );
        }
    }
    #[test]
    fn a_window_with_no_picture_inside_is_refused() {
        let r = rows(&[]);
        let t = r[400].presented;
        assert_eq!(
            summarize(&r, t + 0.2 * P, t + 0.8 * P, 120.0).unwrap_err(),
            "no picture inside the window"
        );
        assert!(summarize(&[], 101.0, 109.0, 120.0).is_err());
    }
    #[test]
    fn a_long_hole_is_a_fault_in_the_middle_or_over_the_end() {
        let middle: Vec<u64> = (200..1000).collect();
        assert!(!judge(&rows(&middle)).faults().is_empty());
        let over_the_end: Vec<u64> = (900..1150).collect();
        let s = judge(&rows(&over_the_end));
        assert_eq!((s.missed, s.faults().len()), (0, 1));
    }
}
