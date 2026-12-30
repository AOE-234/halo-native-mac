//! Optional local trace. No strings from devices, people, files or menu labels.
//! A display link is a deadline, not a presentation receipt from the compositor.
use hn_menu::{Desk, MatchField, ScreenPage, ui::refresh::Tick};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{self, BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) fn page(desk: &Desk) -> &'static str {
    let room = desk.front.room();
    if !desk.ready() {
        return "preparing";
    }
    if room.in_game && !room.show_menu {
        return "loading";
    }
    match room.page {
        ScreenPage::Lobby => "lobby",
        ScreenPage::More => "setup-match",
        ScreenPage::Chooser(field) => match field {
            MatchField::Map if room.plan.mode().id == "campaign" => "mission",
            MatchField::Map => "maps",
            MatchField::Mode => "mode",
            MatchField::Rule => "rules",
            MatchField::Layout => "map-version",
            MatchField::Difficulty => "difficulty",
            MatchField::Skulls => "skulls",
            MatchField::Teams => "teams",
        },
        ScreenPage::Opponents => "opponents",
        ScreenPage::Settings => "settings",
        ScreenPage::Controls if room.inspecting() => "live",
        ScreenPage::Controls if room.in_game => "match-controls",
        ScreenPage::Controls => "controls",
        ScreenPage::Keyboard => "name",
        ScreenPage::Match => "pause",
        ScreenPage::Films => "films",
        ScreenPage::Connect if room.connecting.xbox_step().is_some() => "xbox",
        ScreenPage::Connect => "connect",
        ScreenPage::ChangePlaces => "swap",
        ScreenPage::Setup => "setup",
    }
}
// Keep the last four and a half minutes at 120 Hz. Totals cover the whole run.
const COUNT: usize = 32768;
#[derive(Default)]
struct Total {
    n: u64,
    missing: u64,
    late: u64,
    idle: u64,
    unknown: u64,
    worst: u64,
}
struct Row {
    page: &'static str,
    at: u64,
    work: u64,
    missed: Option<u32>,
    deadlines: u32,
    submitted: bool,
}
#[derive(Default)]
struct Trace {
    rows: VecDeque<Row>,
    total: BTreeMap<&'static str, Total>,
    last: Option<Tick>,
}
impl Trace {
    fn push(
        &mut self,
        page: &'static str,
        start: f64,
        end: f64,
        tick: Option<Tick>,
        submitted: bool,
    ) {
        let work = ((end - start) * 1e6).round() as u64;
        let missed = tick.and_then(|t| {
            let old = self.last?;
            let step = old.target - old.start;
            // Discontinuities (new screen, sleep, rate changes) are not evidence
            // of a dropped frame. Never count a static page as an overrun.
            (step > 0.
                && t.start > old.start
                && t.count > old.count
                && ((t.target - t.start) - step).abs() < step * 0.1)
                .then(|| (((t.start - old.start) / step).round() as u32).saturating_sub(1))
        });
        self.last = tick;
        // Late work can itself prevent a callback. Record every expired
        // deadline on this turn even if the next wait falls back to a timer.
        let deadlines = tick
            .filter(|t| t.target > t.start && end > t.target)
            .map_or(0, |t| {
                ((end - t.target) / (t.target - t.start)).floor() as u32 + 1
            });
        let summary = self.total.entry(page).or_default();
        summary.n += 1;
        summary.idle += u64::from(!submitted);
        summary.missing += u64::from(missed.unwrap_or_default());
        summary.late += u64::from(deadlines);
        summary.unknown += u64::from(missed.is_none());
        summary.worst = summary.worst.max(work);
        if self.rows.len() >= COUNT {
            self.rows.pop_front();
        }
        self.rows.push_back(Row {
            page,
            at: (start * 1e6).round() as u64,
            work,
            missed,
            deadlines,
            submitted,
        });
    }
    fn write(&self, mut out: impl Write) -> io::Result<()> {
        writeln!(
            out,
            "time_us,work_us,page,no_turn_before,deadlines_overrun,submitted"
        )?;
        for row in &self.rows {
            write!(out, "{},{},{},", row.at, row.work, row.page)?;
            if let Some(n) = row.missed {
                write!(out, "{n}")?;
            }
            writeln!(out, ",{},{}", row.deadlines, u8::from(row.submitted))?;
        }
        writeln!(
            out,
            "# page,turns,no_turn_before,deadlines_overrun,idle,unknown,worst_us"
        )?;
        for (name, s) in &self.total {
            writeln!(
                out,
                "# {name},{},{},{},{},{},{}",
                s.n, s.missing, s.late, s.idle, s.unknown, s.worst
            )?;
        }
        out.flush()
    }
}
pub(super) struct Log {
    file: File,
    trace: Trace,
}
impl Log {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        Ok(Self {
            file,
            trace: Trace::default(),
        })
    }
    pub(super) fn record(
        &mut self,
        page: &'static str,
        start: f64,
        end: f64,
        tick: Option<Tick>,
        submitted: bool,
    ) {
        self.trace.push(page, start, end, tick, submitted);
    }
}
impl Drop for Log {
    fn drop(&mut self) {
        if let Err(e) = self.trace.write(BufWriter::new(&self.file)) {
            eprintln!("--log-turns: {e}");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_turns_late_work_and_silence_are_distinct() {
        let mut t = Trace::default();
        let tick = |n: u64| {
            Some(Tick {
                start: n as f64 / 120.,
                target: (n + 1) as f64 / 120.,
                count: n,
                received: 0.,
            })
        };
        t.push("lobby", 0., 0.001, tick(0), false);
        t.push("lobby", 0.025, 0.035, tick(3), true);
        t.push("lobby", 0.04, 0.042, None, false);
        t.push("lobby", 0.1, 0.101, tick(12), true);
        t.push("live", 0.2, 0.23, tick(24), true);
        assert_eq!(t.total["live"].late, 3);
        for _ in 0..COUNT {
            t.push("maps", 9., 9.001, None, false);
        }
        let mut bytes = Vec::new();
        t.write(&mut bytes).unwrap();
        assert!(bytes.len() < 3_000_000);
        let csv = String::from_utf8(bytes).unwrap();
        assert!(csv.contains("# lobby,4,2,1,2,3,10000\n"));
        assert_eq!(csv.lines().count(), COUNT + 5);
    }
}
