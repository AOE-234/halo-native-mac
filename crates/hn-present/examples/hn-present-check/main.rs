//! Checks hn-present. Everything but `--smoke-10s` stays off the screen.
mod gate;
mod headless;
mod painter;
mod smoke;

use hn_present::Mode;
use std::{path::PathBuf, process::ExitCode};

const USAGE: &str = "\
hn-present-check headless [FRAMES=60] [PICTURE.ppm]
    Test pictures at 3840 x 2160 through the presenter with nothing on the screen (use with MTL_DEBUG_LAYER=1).
    Saves the last one if a file is named.
hn-present-check --smoke-10s --out FILE.csv [--mode over-direct-minimum-3|borderless-direct-next-3]
    TAKES THE SCREEN for about 17 seconds. Refuses unless nobody has touched the Mac for 120 seconds, and gives the
    screen back at the first input. FILE.csv has Step 0's columns, FILE.all.csv all of them.
hn-present-check gate              may the screen be taken now?
hn-present-check analyze FILE...   judge frame logs; 1 if any does not count
Exit codes: 0 good, 1 error, 2 wrong use, 3 the screen may not be taken, 4 the run does not count, 5 forced stop";

fn smoke_options(args: &[String]) -> Result<(PathBuf, Mode), String> {
    let (mut out, mut mode) = (None, Mode::default());
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let v = it.next().ok_or_else(|| format!("{k} needs a value"))?;
        match k.as_str() {
            "--out" => out = Some(PathBuf::from(v)),
            "--mode" => mode = v.parse().map_err(|e: hn_abi::HostError| e.0)?,
            _ => return Err(format!("not understood: {k} {v}")),
        }
    }
    let out = out.ok_or("--out is needed")?;
    if out.extension().is_none_or(|e| e != "csv") {
        return Err("--out must end in .csv".into());
    }
    Ok((out, mode))
}

fn done(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("headless") if rest.len() <= 2 => match rest.first().map_or(Ok(60), |s| s.parse()) {
            Ok(frames) if frames > 1 => done(headless::run(frames, rest.get(1).map(PathBuf::from))),
            _ => {
                eprintln!("not a number of frames above 1: {}", rest[0]);
                ExitCode::from(2)
            }
        },
        Some("--smoke-10s") => match smoke_options(rest) {
            Ok((out, mode)) => match smoke::run(&out, mode) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(4),
                Err(smoke::Failed::NotStarted(why)) => {
                    eprintln!("NOT STARTED: {why}");
                    ExitCode::from(3)
                }
                Err(smoke::Failed::Error(e)) => done(Err(e)),
            },
            Err(e) => {
                eprintln!("{e}\n\n{USAGE}");
                ExitCode::from(2)
            }
        },
        Some("gate") if rest.is_empty() => match gate::check(smoke::IDLE) {
            Ok(()) => {
                println!("free");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("{e}");
                ExitCode::from(3)
            }
        },
        Some("window") if rest.is_empty() => done(unseen_window().map_err(|e| e.0)),
        Some("analyze") if !rest.is_empty() => done(hn_present::analyze::table(
            rest,
            &mut std::io::stdout().lock(),
        )),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// The window that comes over the lobby's, made and looked at but never shown. How long that takes is what Play pays.
fn unseen_window() -> hn_abi::HostResult<()> {
    use hn_abi::HostError;
    let main = objc2::MainThreadMarker::new().ok_or(HostError("not the main thread".into()))?;
    let began = std::time::Instant::now();
    let ms = || began.elapsed().as_secs_f64() * 1e3;
    objc2_app_kit::NSApplication::sharedApplication(main);
    println!("an app after {:.1} ms", ms());
    let screen = hn_present::Screen::numbered(main, None)?;
    println!("{}, after {:.1} ms", screen.about, ms());
    let layer = objc2_quartz_core::CAMetalLayer::new();
    hn_present::GameWindow::check_unseen(&screen, &layer)?;
    println!("two windows made, none shown, after {:.1} ms", ms());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smoke_run_has_no_way_around_the_idle_check() {
        let o = |args: &[&str]| {
            smoke_options(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(
            o(&["--out", "a.csv"]),
            Ok((PathBuf::from("a.csv"), Mode::default()))
        );
        assert_eq!(
            o(&["--mode", "borderless-direct-next-3", "--out", "a.csv"])
                .unwrap()
                .1,
            Mode::BorderlessDirect
        );
        for wrong in [
            &["--idle", "0"][..],
            &["--out"],
            &[],
            &["--out", "a"],
            &["--out", "a.csv", "--mode", "x"],
        ] {
            assert!(o(wrong).is_err(), "{wrong:?}");
        }
        const { assert!(smoke::IDLE >= 120.0) };
    }
}
