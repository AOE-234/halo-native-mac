//! No NSWindow, application, sound or controller readers. Count turn starts
//! in display time, not in equal slices of wall clock measured from launch.
use hn_menu::ui::refresh;
use objc2::{MainThreadMarker, rc::autoreleasepool};
use objc2_app_kit::NSScreen;
use objc2_quartz_core::CACurrentMediaTime as time;
use refresh::{Clock, Tick};
use std::{
    env,
    io::{BufWriter, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
fn main() -> Result<(), String> {
    autoreleasepool(|_| probe())
}
fn probe() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let seconds: f64 = args
        .next()
        .ok_or("seconds")?
        .parse()
        .map_err(|_| "seconds")?;
    let output = args.next().ok_or("csv")?;
    let mtm = MainThreadMarker::new().ok_or("main thread")?;
    let screen = NSScreen::mainScreen(mtm).ok_or("No display")?;
    let hz = screen.maximumFramesPerSecond().clamp(60, 120) as f64;
    let period = 1. / hz;
    let old = env::var_os("HN_MEASURE_OLD_PACE").is_some();
    let clock = Clock::new(&screen, mtm);
    let warm = time();
    while time() - warm < 1. && clock.tick().count < 20 {
        clock.pump(0.025);
    }
    if clock.tick().count < 2 {
        return Err(format!("No NSScreen ticks, maximum={hz}"));
    }
    let mut turns = Vec::with_capacity(10000);
    let mut ticks = Vec::with_capacity(10000);
    let mut child = if let Some(program) = args.next() {
        let log = std::fs::File::create(format!("{output}.load")).map_err(|e| e.to_string())?;
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .spawn()
            .map_err(|e| e.to_string())?;
        // SAFETY: same temporary scheduling policy as Ahead::load, for our own child.
        if unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, child.id(), libc::PRIO_DARWIN_BG) }
            != 0
        {
            return Err("load priority".into());
        }
        Some(child)
    } else {
        None
    };
    let begin = time();
    let mut seen = clock.tick().count;
    let mut pacer = if old {
        refresh::Pacer::default()
    } else {
        refresh::Pacer::interactive(mtm)
    };
    let mut clock = Some(clock);
    if !old {
        clock.take();
    }
    while time() - begin < seconds {
        let start = Instant::now();
        let now = time();
        turns.push(now);
        let Some(clock) = clock.as_ref() else {
            if let Some(tick) = autoreleasepool(|_| pacer.wait(Some(&screen), mtm, now, period)) {
                ticks.push(tick);
            }
            continue;
        };
        autoreleasepool(|_| clock.pump(0.));
        let tick = clock.tick();
        if tick.count != seen {
            ticks.push(tick);
            seen = tick.count;
        }
        // This is the original lobby pacer under measurement.
        std::thread::sleep(Duration::from_secs_f64(period).saturating_sub(start.elapsed()));
    }
    if let Some(ref mut c) = child {
        drop(c.stdin.take());
        let status = c.wait().map_err(|e| e.to_string())?;
        println!("ahead {status}");
        if !status.success() {
            return Err("load failed".into());
        }
    }
    let mut out = BufWriter::new(std::fs::File::create(output).map_err(|e| e.to_string())?);
    summarize(&ticks, &turns, period, begin, &mut out).map_err(|e| e.to_string())
}
fn summarize(
    ticks: &[Tick],
    turns: &[f64],
    period: f64,
    begin: f64,
    out: &mut impl Write,
) -> std::io::Result<()> {
    let (mut zero, mut two, mut slots, mut gaps) = (0, 0, 0, 0);
    let mut worst = 0_f64;
    let mut arrival = 0_f64;
    let mut intervals = Vec::new();
    writeln!(out, "start,target,received,first_turn,turns")?;
    for pair in ticks.windows(2) {
        let t = pair[0];
        let span = pair[1].start - t.start;
        let step = t.target - t.start;
        if step <= 0. || span <= 0. {
            continue;
        }
        let count = (span / step).round().max(1.) as usize;
        intervals.push(step);
        gaps += count - 1;
        arrival = arrival.max(t.received - t.start);
        for i in 0..count {
            let at = t.start + span * i as f64 / count as f64;
            let end = t.start + span * (i + 1) as f64 / count as f64;
            if at < begin || end > *turns.last().unwrap_or(&0.) {
                continue;
            }
            let index = turns.partition_point(|&v| v < at);
            let n = turns.partition_point(|&v| v < end) - index;
            slots += 1;
            zero += usize::from(n == 0);
            two += usize::from(n > 1);
            let turn = turns[index];
            worst = worst.max(turn - at);
            writeln!(
                out,
                "{:.6},{:.6},{:.6},{:.6},{}",
                at - begin,
                end - begin,
                t.received - begin,
                turn - begin,
                n
            )?;
        }
    }
    intervals.sort_by(f64::total_cmp);
    let actual = intervals.get(intervals.len() / 2).copied().unwrap_or(0.);
    println!(
        "period {:.3} ms, link {:.3} ms, turns {}, callbacks {}, inferred gaps {}, slots {slots}, empty {zero}, multiple {two}, worst to next turn {:.3} ms, callback phase max {:.3} ms",
        period * 1000.,
        actual * 1000.,
        turns.len(),
        ticks.len(),
        gaps,
        worst * 1000.,
        arrival * 1000.
    );
    out.flush()
}
