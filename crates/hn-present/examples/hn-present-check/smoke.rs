//! `--smoke-10s`: ten measured seconds of the real thing, only while nobody uses the Mac.
use crate::{
    gate,
    painter::{HEIGHT, Painter, WIDTH, queue},
};
use hn_abi::{Presenter, services::Frame};
use hn_present::{
    GameWindow, MetalPresenter, Mode, Screen, Setup, analyze,
    framelog::{Columns, write_csv},
    now,
};
use objc2::{MainThreadMarker, rc::autoreleasepool};
use objc2_foundation::{NSProcessInfo, NSQualityOfService, NSThread};
use objc2_metal::MTLPixelFormat;
use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

/// Seconds the Mac must have been left alone. There is no option to change it.
pub const IDLE: f64 = 120.0;
const SECONDS: f64 = 10.0;
const WARM_UP: f64 = 3.0;
/// Longest the screen may be held, whatever goes wrong.
const LIMIT: f64 = 40.0;

pub enum Failed {
    /// Nothing appeared on the screen.
    NotStarted(String),
    Error(String),
}
impl From<String> for Failed {
    fn from(e: String) -> Self {
        Self::Error(e)
    }
}
impl From<hn_abi::HostError> for Failed {
    fn from(e: hn_abi::HostError) -> Self {
        Self::Error(e.0)
    }
}

/// Plays the game's part on a thread of its own until `stop`.
fn draw(
    painter: &Painter,
    (width, height): (u32, u32),
    screen: &dyn Presenter,
    stop: &AtomicBool,
) -> Result<(), String> {
    NSThread::currentThread().setQualityOfService(NSQualityOfService::UserInteractive);
    let mut n = 0u32;
    while !stop.load(Relaxed) {
        autoreleasepool(|_| {
            let began = now();
            let texture = NonNull::from(painter.paint(n)?).cast();
            let encode = Duration::from_secs_f64((now() - began).max(0.0));
            let (number, game_step) = (u64::from(n), u64::from(n / 2));
            let frame = Frame {
                texture,
                width,
                height,
                number,
                game_step,
                turn: Duration::ZERO,
                encode,
            };
            screen.present(frame).map_err(|e| e.0)
        })?;
        n += 1;
    }
    Ok(())
}

/// `false`: it ran, but the numbers do not count.
pub fn run(out: &Path, mode: Mode) -> Result<bool, Failed> {
    gate::check(IDLE).map_err(Failed::NotStarted)?;
    let mtm = MainThreadMarker::new().ok_or_else(|| "not on the main thread".to_owned())?;
    let screen = Screen::find(mtm, WIDTH, HEIGHT, 120.0)?;
    let size = (screen.width, screen.height);
    let queue = queue()?;
    let painter = Painter::new(queue.clone(), MTLPixelFormat::RGBA8Unorm, size)?;
    let setup = Setup {
        mode,
        width: size.0,
        height: size.1,
        hz: screen.hz,
        log_room: 1 << 14,
        ..Setup::new(queue)
    };
    let presenter = Arc::new(MetalPresenter::on_screen(setup)?);
    let layer = presenter.layer().ok_or_else(|| "no layer".to_owned())?;

    // Last look before anything appears.
    gate::check(IDLE).map_err(Failed::NotStarted)?;
    let began = now();
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs_f64(LIMIT));
        eprintln!(
            "STOPPED: still running after {LIMIT:.0} s, so the screen is given back by force"
        );
        std::process::exit(5);
    });
    // Any input since then means the user is back.
    let alone = move || gate::idle_seconds() + 0.05 >= now() - began;
    let window = match GameWindow::open(
        &screen,
        &layer,
        screen.covering(mode),
        "Halo Native screen test",
        alone,
    ) {
        Ok(window) => window,
        Err(e) if !alone() => {
            println!("NOT COUNTED: the user came back ({e})");
            return Ok(false);
        }
        Err(e) => return Err(e.into()),
    };

    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let (presenter, stop) = (presenter.clone(), stop.clone());
        std::thread::Builder::new()
            .name("encoder".into())
            .spawn(move || draw(&painter, size, &*presenter, &stop))
            .map_err(|e| e.to_string())?
    };
    let from = now() + WARM_UP;
    let to = from + SECONDS;
    let (mut ticks, mut hidden, mut inactive) = (0u32, 0u32, 0u32);
    // Half a second more, so that the picture after the window's end is known too.
    let whole = window.run(WARM_UP + SECONDS + 0.5, || {
        if now() > from && now() < to {
            ticks += 1;
            hidden += u32::from(!window.is_visible());
            inactive += u32::from(!window.is_active());
        }
        alone() && !thread.is_finished()
    });
    let back = !alone();
    stop.store(true, Relaxed);
    let pixels = window.pixels();
    let opaque = window.is_opaque();
    if !back {
        window.run(0.3, || true); // the last pictures' answers
    }
    window.close();
    let drawing = thread
        .join()
        .unwrap_or_else(|_| Err("the drawing thread panicked".into()));

    let counts = presenter.counts();
    let why = if back {
        Some("the user came back".to_owned())
    } else if let Err(e) = drawing {
        Some(e)
    } else if !whole {
        Some("the drawing stopped early".into())
    } else if pixels != screen.set {
        Some(format!("the view was {} x {} pixels", pixels.0, pixels.1))
    } else if counts.gpu_errors + counts.no_drawable + counts.forgotten > 0 {
        Some("graphics error, no drawable or a full log".into())
    } else if counts.distinct != counts.handed_over {
        Some("a picture was handed over twice".into())
    } else if hidden > 0 {
        Some("the window was covered".into())
    } else {
        None
    };
    let mut meta: Vec<(String, String)> = [
        ("mode", mode.to_string()),
        ("valid", if why.is_none() { "yes" } else { "no" }.into()),
        ("program", "hn-present-check --smoke-10s".into()),
        ("screen", screen.about.clone()),
        ("hz", screen.hz.to_string()),
        (
            "system",
            NSProcessInfo::processInfo()
                .operatingSystemVersionString()
                .to_string(),
        ),
        ("window_from", format!("{from:.9}")),
        ("window_to", format!("{to:.9}")),
        ("view_pixels", format!("{}x{}", pixels.0, pixels.1)),
        ("window_opaque", opaque.to_string()),
        (
            "ticks_hidden_inactive",
            format!("{ticks} {hidden} {inactive}"),
        ),
        ("counts", format!("{counts:?}")),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .to_vec();
    if let Some(why) = why {
        meta.push(("why_invalid".into(), why));
    }
    let entries = presenter.log().take_all();
    for (path, columns) in [
        (out.to_owned(), Columns::Step0),
        (out.with_extension("all.csv"), Columns::All),
    ] {
        File::create(&path)
            .and_then(|f| write_csv(&mut BufWriter::new(f), &meta, &entries, columns))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote {}", path.display());
    }
    // Judged from the file, as anybody else would.
    let judged = analyze::table(&[out.display().to_string()], &mut std::io::stdout().lock());
    Ok(judged.is_ok())
}
