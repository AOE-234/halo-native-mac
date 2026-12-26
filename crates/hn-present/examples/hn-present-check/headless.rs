//! Test pictures through the presenter with nothing on the screen.
use crate::painter::{HEIGHT, Painter, WIDTH, queue, read_number};
use hn_abi::{Presenter, services::Frame};
use hn_present::{FrameInfo, MetalPresenter, Mode, Setup, Texture};
use objc2::rc::autoreleasepool;
use objc2_metal::MTLPixelFormat;
use objc2_quartz_core::CAMetalDrawable;
use std::{
    collections::HashSet,
    fs::File,
    hash::{DefaultHasher, Hasher},
    io::BufWriter,
    path::PathBuf,
    ptr::NonNull,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The number read back from each picture and a checksum of all its dots, or what was wrong with it.
type Seen = Arc<Mutex<Vec<Result<(u32, u64), String>>>>;

/// Also uses the high bits, which a short run would never reach.
fn spread(i: u32) -> u32 {
    i | (i.wrapping_mul(0x9E37_79B9) & 0xFFFF_0000)
}

fn frame(texture: &Texture, i: u32) -> Frame {
    Frame {
        texture: NonNull::from(texture).cast(),
        width: WIDTH,
        height: HEIGHT,
        number: u64::from(i),
        game_step: u64::from(i / 2),
        turn: Duration::from_millis(4),
        encode: Duration::from_millis(1),
    }
}

pub fn run(frames: u32, save: Option<PathBuf>) -> Result<(), String> {
    for (format, name) in [
        (MTLPixelFormat::RGBA8Unorm, "RGBA, converted"),
        (MTLPixelFormat::BGRA8Unorm, "BGRA, copied"),
    ] {
        off_screen(
            frames,
            format,
            name,
            save.clone()
                .filter(|_| format == MTLPixelFormat::RGBA8Unorm),
        )?;
    }
    for mode in Mode::ALL {
        unattached(frames, mode)?;
    }
    Ok(())
}

/// Draws, presents through the trait, reads every picture back, and wants each one right, in order and unlike all others.
fn off_screen(
    frames: u32,
    format: MTLPixelFormat,
    name: &str,
    save: Option<PathBuf>,
) -> Result<(), String> {
    let queue = queue()?;
    let painter = Painter::new(queue.clone(), format, (WIDTH, HEIGHT))?;
    let seen = Seen::default();
    let (out, last) = (seen.clone(), u64::from(frames - 1));
    let presenter = MetalPresenter::off_screen(
        Setup {
            format,
            ..Setup::new(queue)
        },
        move |p| {
            let mut hash = DefaultHasher::new();
            hash.write(p.bgra);
            let mut result = read_number(p).map(|n| (n, hash.finish()));
            if let Some(path) = save.as_ref().filter(|_| p.info.number == last) {
                let saved = File::create(path).and_then(|f| p.write_ppm(&mut BufWriter::new(f)));
                if let Err(e) = saved {
                    result = Err(format!("{}: {e}", path.display()));
                }
            }
            out.lock()
                .expect("only this function locks it")
                .push(result);
        },
    )
    .map_err(|e| e.0)?;
    let screen: &dyn Presenter = &presenter;
    let began = Instant::now();
    for i in 0..frames {
        autoreleasepool(|_| {
            screen
                .present(frame(painter.paint(spread(i))?, i))
                .map_err(|e| e.0)
        })?;
    }
    let took = began.elapsed();
    let seen = std::mem::take(&mut *seen.lock().expect("nobody else holds it"));
    if seen.len() != frames as usize {
        return Err(format!("{} of {frames} pictures arrived", seen.len()));
    }
    let mut different = HashSet::new();
    for (i, picture) in (0..).zip(seen) {
        let (number, hash) = picture?;
        if number != spread(i) {
            return Err(format!(
                "picture {i} should be {:#x} and reads back as {number:#x}",
                spread(i)
            ));
        }
        different.insert(hash);
    }
    if different.len() != frames as usize {
        return Err(format!(
            "only {} of {frames} pictures differ from all others",
            different.len()
        ));
    }
    let log = screen.take_log();
    let right = (0..).zip(&log).all(|(i, r)| {
        r.number == i && r.game_step == i / 2 && r.presented_at == 0.0 && r.gpu > Duration::ZERO
    });
    let c = presenter.counts();
    if log.len() != frames as usize
        || !right
        || (c.distinct, c.gpu_errors) != (u64::from(frames), 0)
    {
        return Err(format!(
            "the frame log is wrong: {} lines, {c:?}",
            log.len()
        ));
    }
    let gpu: Duration = log.iter().map(|r| r.gpu).sum();
    println!(
        "off screen, {name}: {}/{frames} different pictures at {WIDTH} x {HEIGHT}, numbers and colours right, {} log lines, {:.3} ms of graphics time each, {:.1} s",
        different.len(),
        log.len(),
        gpu.as_secs_f64() * 1e3 / f64::from(frames),
        took.as_secs_f64()
    );
    Ok(())
}

/// The very path the screen gets, `nextDrawable` to `presentDrawable`, on a layer that is in no window.
fn unattached(frames: u32, mode: Mode) -> Result<(), String> {
    let queue = queue()?;
    let painter = Painter::new(queue.clone(), MTLPixelFormat::RGBA8Unorm, (WIDTH, HEIGHT))?;
    let direct = Painter::new(queue.clone(), MTLPixelFormat::BGRA8Unorm, (WIDTH, HEIGHT))?;
    let presenter = MetalPresenter::on_screen(Setup {
        mode,
        ..Setup::new(queue)
    })
    .map_err(|e| e.0)?;
    for i in 0..frames {
        autoreleasepool(|_| {
            if i % 2 == 0 {
                return presenter
                    .present(frame(painter.paint(i)?, i))
                    .map_err(|e| e.0);
            }
            // The other way in: draw straight into the drawable.
            let next = presenter.next_drawable().ok_or("no drawable")?;
            let cb = direct.encode(&next.drawable.texture(), i)?;
            let info = FrameInfo {
                number: u64::from(i),
                ..FrameInfo::default()
            };
            presenter.present_drawable(&cb, next, info).map_err(|e| e.0)
        })?;
    }
    std::thread::sleep(Duration::from_millis(300)); // the last pictures' answers
    let entries = presenter.log().take_all();
    let finished = entries.iter().filter(|e| e.gpu_end > e.gpu_start).count();
    let answered = entries.iter().filter(|e| !e.presented.is_nan()).count();
    let c = presenter.counts();
    println!(
        "unattached layer, {mode}: {} handed over, {finished} drawn, {answered} answered by macOS",
        entries.len()
    );
    if finished != frames as usize
        || (c.distinct, c.no_drawable, c.gpu_errors) != (u64::from(frames), 0, 0)
    {
        return Err(format!("some pictures never finished: {c:?}"));
    }
    Ok(())
}
