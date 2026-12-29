//! Step 0, job 4: how evenly can this Mac and this screen show 3840 x 2160 at 120 Hz at best?
mod analyze;
mod gate;
mod live;
mod render;

use live::{Options, Pace};
use std::process::ExitCode;

const USAGE: &str = "\
step0-screen run --out FILE.csv [--window space|borderless] [--opaque yes|no]
                 [--pace link|next|minimum|transaction] [--drawables 2|3] [--latency N]
                 [--seconds 25] [--warmup 3] [--idle 60]
    One full-screen run. It refuses unless the player has left the Mac alone for --idle seconds, and gives
    the screen back at the first input. --idle 0 only with the player's go-ahead: then any key ends it.
    --opaque yes lets macOS show the picture directly, no makes it composite.
step0-screen gate [SECONDS]        may the screen be taken now?
step0-screen analyze FILE.csv...   judge raw files again; 1 if any does not count
step0-screen headless [FRAMES]     draw with nothing on the screen (use with MTL_DEBUG_LAYER=1)
step0-screen provoke               break a Metal rule on purpose (refused without HN_ALLOW_PROVOKE=1)
step0-screen picture N FILE.ppm    save frame N to look at
Exit codes: 0 good, 1 error, 2 wrong use, 3 the screen may not be taken, 4 the run does not count, 5 forced stop";

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        space: true,
        opaque: false,
        pace: Pace::Link,
        drawables: 3,
        latency: None,
        seconds: 25.0,
        warmup: 3.0,
        idle: 60.0,
        out: String::new(),
    };
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let v = it
            .next()
            .ok_or_else(|| format!("{k} needs a value"))?
            .as_str();
        let num = || {
            v.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .ok_or_else(|| format!("{k}: not a number: {v}"))
        };
        match (k.as_str(), v) {
            ("--window", "space") => o.space = true,
            ("--window", "borderless") => o.space = false,
            ("--opaque", "yes") => o.opaque = true,
            ("--opaque", "no") => o.opaque = false,
            ("--pace", "link") => o.pace = Pace::Link,
            ("--pace", "next") => o.pace = Pace::Next,
            ("--pace", "minimum") => o.pace = Pace::Minimum,
            ("--pace", "transaction") => o.pace = Pace::Transaction,
            ("--drawables", "2") => o.drawables = 2,
            ("--drawables", "3") => o.drawables = 3,
            ("--latency", _) => o.latency = Some(num()? as f32),
            ("--seconds", _) => o.seconds = num()?,
            ("--warmup", _) => o.warmup = num()?,
            ("--idle", _) => o.idle = num()?,
            ("--out", _) => o.out = v.to_owned(),
            _ => return Err(format!("not understood: {k} {v}")),
        }
    }
    if o.out.is_empty() {
        return Err("--out is needed".into());
    }
    if o.latency.is_some() && o.pace != Pace::Link {
        return Err("--latency only works with --pace link".into());
    }
    Ok(o)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let done = |r: Result<(), String>| match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::from(1)
        }
    };
    match args.first().map(String::as_str) {
        Some("run") => {
            let o = match options(rest) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("{e}\n\n{USAGE}");
                    return ExitCode::from(2);
                }
            };
            if let Err(e) = gate::check(o.idle) {
                eprintln!("NOT STARTED: {e}");
                return ExitCode::from(3);
            }
            match live::run(&o) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(4),
                Err(e) => done(Err(e)),
            }
        }
        Some("gate") => {
            match gate::check(rest.first().and_then(|s| s.parse().ok()).unwrap_or(60.0)) {
                Ok(()) => {
                    println!("free");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    println!("{e}");
                    ExitCode::from(3)
                }
            }
        }
        Some("analyze") if !rest.is_empty() => done(analyze::table(rest)),
        Some("headless") => done(live::headless(
            rest.first().and_then(|s| s.parse().ok()).unwrap_or(240),
        )),
        Some("provoke") => done(live::provoke()),
        Some("picture") if rest.len() == 2 => done(
            rest[0]
                .parse()
                .map_err(|_| "not a frame number".to_owned())
                .and_then(|n| render::Renderer::new(render::Log::new(1))?.picture(n, &rest[1])),
        ),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
