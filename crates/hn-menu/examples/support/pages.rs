//! 4K submission costs. Same menu, prefetched assets and card layers as Window,
//! in one reusable bitmap without a window or a controller reader.
use super::*;
use hn_menu::{
    Room,
    ui::{Presentation, Surface},
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use std::{collections::BTreeMap, path::Path, time::Instant};
const W: usize = 3840;
const H: usize = 2160;
use hn_menu::ui::refresh::Pacer;
struct Samples(
    BTreeMap<String, Vec<f64>>,
    Pacer,
    objc2::MainThreadMarker,
    objc2::rc::Retained<NSScreen>,
    f64,
);
impl Samples {
    fn new() -> Result<Self, String> {
        let main = objc2::MainThreadMarker::new().ok_or("main thread")?;
        let screen = NSScreen::mainScreen(main).ok_or("screen")?;
        Ok(Self(
            BTreeMap::new(),
            Pacer::interactive(main),
            main,
            screen,
            0.,
        ))
    }
    fn pace(&mut self) {
        autoreleasepool(|_| self.1.wait(Some(&self.3), self.2, self.4, 1. / 120.));
        self.4 = Pacer::now();
    }
    fn add(&mut self, label: &str, ms: f64) {
        self.0.entry(label.to_owned()).or_default().push(ms);
    }
}
impl Samples {
    fn time(&mut self, label: &str, f: impl FnOnce()) {
        self.pace();
        let start = Instant::now();
        autoreleasepool(|_| f());
        let us = start.elapsed().as_secs_f64() * 1000.;
        self.0.entry(label.to_string()).or_default().push(us);
    }
    fn report(self, out: &Path) -> Result<(), String> {
        let mut raw = String::from("operation,sample,ms\n");
        println!("operation,n,first_ms,median_ms,p99_ms,worst_ms");
        for (key, mut times) in self.0 {
            for (i, t) in times.iter().enumerate() {
                raw += &format!("{key},{i},{t:.6}\n");
            }
            let first = times[0];
            times.sort_by(f64::total_cmp);
            let n = times.len();
            println!(
                "{key},{n},{first:.4},{:.4},{:.4},{:.4}",
                times[n / 2],
                times[(99 * n).div_ceil(100) - 1],
                times[n - 1]
            );
        }
        std::fs::write(out.join("samples.csv"), raw).map_err(|e| e.to_string())
    }
}
pub(super) fn measure(d: &mut Desk, a: &mut Artwork, out: &Path) -> Result<(), String> {
    // SAFETY: the fixed 3840x2160 buffer belongs to AppKit throughout the test.
    let bits=unsafe{NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(NSBitmapImageRep::alloc(),std::ptr::null_mut(),W as isize,H as isize,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),(W*4) as isize,32)}.ok_or("bitmap")?;
    let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bits)
        .ok_or("context")?
        .CGContext();
    let old = NSGraphicsContext::currentContext();
    let flipped = NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true);
    NSGraphicsContext::setCurrentContext(Some(&flipped));
    let (w, h) = (W as f64, H as f64);
    CGContext::translate_ctm(Some(&cg), 0., h);
    CGContext::scale_ctm(Some(&cg), 1., -1.);
    let parent = CALayer::layer();
    parent.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w, h)));
    parent.setGeometryFlipped(true);
    let mut stage = Presentation::new(a);
    let mut stats = Samples::new()?;
    let surface = Surface {
        width: w,
        height: h,
        ratio: 1.,
    };
    // Record the first complete tree after a seat change or a navigation
    // edge as well as the main-thread cost of submitting that edge.
    let mut waits = Vec::new();
    let mut outstanding = None;
    let mut previous_seats = 0;
    let mut turn = |desk: &mut Desk, force: bool| {
        let pressed = desk.take_pressed();
        let r = desk.front.room();
        let n = r.party.seats.len();
        let event = if n != previous_seats && r.page == Page::Lobby && !r.in_game {
            Some(if n > previous_seats {
                "join-arrival"
            } else {
                "leave-arrival"
            })
        } else if pressed && matches!(r.page,Page::Chooser(f) if r.is_grid(f)) {
            Some(if r.plan.mode().id == "campaign" {
                "mission-step-arrival"
            } else {
                "map-step-arrival"
            })
        } else {
            None
        };
        previous_seats = n;
        if force || pressed || event.is_some() {
            outstanding = event.map(|label| (label, Instant::now()));
        }
        stage.tick(&parent, desk, surface, force && desk.ready(), pressed);
        CATransaction::flush();
        if !stage.pending()
            && let Some((label, start)) = outstanding.take()
        {
            waits.push((label, start.elapsed().as_secs_f64() * 1000.));
        }
        stage.pending()
    };
    fn complete(
        turn: &mut dyn FnMut(&mut Desk, bool) -> bool,
        stats: &mut Samples,
        label: &str,
        d: &mut Desk,
        action: &mut dyn FnMut(&mut Desk),
    ) {
        stats.pace();
        let begin = Instant::now();
        let mut first = true;
        loop {
            let start = Instant::now();
            let pending = autoreleasepool(|_| {
                if first {
                    action(d);
                }
                turn(d, first)
            });
            let work = start.elapsed().as_secs_f64() * 1000.;
            stats.add(if first { label } else { "pending" }, work);
            if !pending {
                break;
            }
            assert!(
                begin.elapsed().as_secs() < 5,
                "page failed to arrive: {label}"
            );
            first = false;
            stats.pace();
        }
        stats.add(
            &format!("{label}-visible"),
            begin.elapsed().as_secs_f64() * 1000.,
        );
    }
    complete(&mut turn, &mut stats, "first-preparing", d, &mut |_| {});
    for n in 0..24 {
        stats.time("preparing", || {
            d.pads(&[], n as f64 / 120.);
            turn(d, true);
        });
    }
    d.line(&Report::WarmUp.to_line(), 0.25)?;
    d.line(&Report::Ready.to_line(), 0.26)?;
    stats.time("setup", || {
        turn(d, true);
    });
    for i in 0..24 {
        stats.time("setup", || {
            d.front.menu().unwrap().cursor = i % 2;
            turn(d, true);
        });
    }
    d.press(Zone::SetUp);
    stats.time("lobby-empty", || {
        turn(d, true);
    });
    let mut pads = devices(4);
    let mut t = 1.;
    for n in [1, 4] {
        d.pads(&pads[..n], t);
        for pad in &mut pads[..n] {
            pad.pad.buttons = B::SOUTH;
        }
        t += 0.03;
        d.pads(&pads[..n], t);
        for pad in &mut pads[..n] {
            pad.pad.buttons = 0;
        }
        for _ in 0..90 {
            stats.time("joining", || {
                t += 1. / 120.;
                d.pads(&pads[..n], t);
                turn(d, false);
            });
        }
        if d.front.room().party.seats.len() != n {
            return Err(format!("Expected {n} players"));
        }
        let label = format!("moving-{n}");
        for frame in 0..480 {
            for (index, p) in pads[..n].iter_mut().enumerate() {
                let angle = frame as f64 * 0.12 + index as f64;
                p.pad.right_x = (angle.cos() * 18000.) as i16;
                p.pad.left_y = (angle.sin() * 18000.) as i16;
            }
            stats.time(&label, || {
                t += 1. / 120.;
                d.pads(&pads[..n], t);
                turn(d, false);
            });
        }
        for pad in &mut pads[..n] {
            pad.pad = Default::default();
        }
        for _ in 0..200 {
            stats.time("idle", || {
                t += 1. / 120.;
                d.pads(&pads[..n], t);
                turn(d, false);
            });
        }
    }
    let lobby = d.front.room().clone();
    let mut campaign = lobby.clone();
    let mode = campaign
        .plan
        .game()
        .modes
        .iter()
        .position(|m| m.id == "campaign")
        .ok_or("campaign")?;
    campaign.plan.change_mode(mode);
    let mut teams = lobby.clone();
    let mode = teams
        .plan
        .game()
        .modes
        .iter()
        .position(|m| m.id == "ctf")
        .ok_or("ctf")?;
    teams.plan.change_mode(mode);
    let mut largest = lobby.clone();
    let missions = campaign.clone();
    for g in 0..lobby.plan.data.games.len() {
        let mut r = lobby.clone();
        r.plan.change_title(g);
        for m in 0..r.plan.game().modes.len() {
            r.plan.change_mode(m);
            if !r.plan.mode().is_coop() && r.plan.map_count() > largest.plan.map_count() {
                largest = r.clone();
            }
        }
    }
    let mut page = |label: &str, source: &Room, open: fn(&mut Room)| {
        let back = format!("{label}-back");
        for _ in 0..9 {
            *d.front.menu().unwrap() = source.clone();
            complete(&mut turn, &mut stats, label, d, &mut |d| {
                open(d.front.menu().unwrap())
            });
            complete(&mut turn, &mut stats, &back, d, &mut |d| {
                let r = d.front.menu().unwrap();
                r.in_game = false;
                r.show_menu = false;
                r.open(Page::Lobby);
            });
        }
    };
    page("mode", &lobby, |r| r.open(Page::Chooser(Field::Mode)));
    page("maps", &lobby, |r| r.open(Page::Chooser(Field::Map)));
    page("setup-match", &lobby, |r| r.act(Zone::More));
    page("rules", &lobby, |r| r.open(Page::Chooser(Field::Rule)));
    page("map-version", &lobby, |r| {
        r.open(Page::Chooser(Field::Layout))
    });
    page("teams", &teams, |r| r.open(Page::Chooser(Field::Teams)));
    page("mission", &campaign, |r| r.open(Page::Chooser(Field::Map)));
    page("difficulty", &campaign, |r| {
        r.open(Page::Chooser(Field::Difficulty))
    });
    page("skulls", &campaign, |r| {
        r.open(Page::Chooser(Field::Skulls))
    });
    page("opponents", &lobby, |r| r.open(Page::Opponents));
    page("swap", &lobby, |r| r.act(Zone::ChangePlaces));
    page("connect", &lobby, |r| r.act(Zone::Connect));
    page("xbox", &lobby, |r| {
        r.act(Zone::Connect);
        r.act(Zone::Method(1))
    });
    page("films", &lobby, |r| r.open(Page::Films));
    page("settings", &lobby, |r| r.open(Page::Settings));
    page("live", &lobby, |r| {
        r.act(Zone::Seat(0));
        r.now += 0.3;
    });
    page("controls", &lobby, |r| r.open(Page::Controls));
    page("name", &lobby, |r| {
        r.open(Page::Controls);
        r.act(Zone::Name)
    });
    page("pause", &lobby, |r| {
        r.in_game = true;
        r.show_menu = true;
        r.open(Page::Match)
    });
    page("match-controls", &lobby, |r| {
        r.in_game = true;
        r.show_menu = true;
        r.open(Page::Controls)
    });
    page("loading", &lobby, |r| {
        r.in_game = true;
        r.busy_text = "Loading…".into()
    });
    *d.front.menu().unwrap() = lobby.clone();
    d.front.menu().unwrap().in_game = true;
    for i in 0..60 {
        stats.time("loading-motion", || {
            t += 1. / 120.;
            d.pads(&pads, t);
            turn(d, i == 0);
        });
    }
    *d.front.menu().unwrap() = lobby.clone();
    d.press(Zone::Seat(0));
    for i in 0..120 {
        pads[0].pad.left_trigger = (i * 7 % 256) as u8;
        pads[0].pad.left_x = ((i as f64 * 0.25).sin() * 22000.) as i16;
        stats.time("live-moving", || {
            t += 1. / 120.;
            d.pads(&pads, t);
            turn(d, false);
        });
    }
    pads[0].pad = Default::default();
    *d.front.menu().unwrap() = lobby.clone();
    for n in (1..4).rev() {
        stats.time("leaving", || {
            t += 1. / 120.;
            d.front.menu().unwrap().party.remove(n, t);
            d.pads(&pads[..n], t);
            turn(d, true);
        });
        for _ in 0..30 {
            stats.time("leaving", || {
                t += 1. / 120.;
                d.pads(&pads[..n], t);
                turn(d, false);
            });
        }
    }
    for (label, mut largest) in [("held", largest), ("mission-held", missions)] {
        largest.open(Page::Chooser(Field::Map));
        largest.cursor = 0;
        let cells = largest.actions().len();
        eprintln!("{} {} grid cells", largest.plan.game().short, cells);
        *d.front.menu().unwrap() = largest;
        turn(d, true);
        pads[0].pad.buttons = B::RIGHT;
        for _ in 0..(cells * 18 + 120) {
            stats.pace();
            let before = d.front.room().cursor;
            let start = Instant::now();
            autoreleasepool(|_| {
                t += 1. / 120.;
                d.pads(&pads, t);
                turn(d, false);
            });
            let after = d.front.room().cursor;
            let key = if before / 12 != after / 12 {
                "held-crossing"
            } else if before != after {
                "held-step"
            } else {
                "held-steady"
            };
            stats
                .0
                .entry(key.replacen("held", label, 1))
                .or_default()
                .push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    NSGraphicsContext::setCurrentContext(old.as_deref());
    for (label, ms) in waits {
        stats.add(label, ms);
    }
    stats.report(out)
}

// Exercise the presented tree itself, including two controller edges between
// refreshes. There is no application window and no actual launch is executed.
pub(super) fn walk(d: &mut Desk, a: &Artwork, out: &Path) -> Result<(), String> {
    let mut stats = Samples::new()?;
    let mut stage = Presentation::new(a);
    let root = CALayer::layer();
    root.setGeometryFlipped(true);
    let size = Surface {
        width: W as f64,
        height: H as f64,
        ratio: 1.,
    };
    let mut pads = devices(2);
    let mut now = 0.;
    let mut step =
        |stage: &mut Presentation, d: &mut Desk, pads: &[Device], s: Surface, dt: f64| {
            now += dt;
            d.pads(pads, now);
            let pressed = d.take_pressed();
            root.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(s.width, s.height)));
            stage.tick(&root, d, s, false, pressed);
            CATransaction::flush();
        };
    type Step<'a> = dyn FnMut(&mut Presentation, &mut Desk, &[Device], Surface, f64) + 'a;
    let mut settle = |stage: &mut Presentation,
                      d: &mut Desk,
                      pads: &[Device],
                      s: Surface,
                      step: &mut Step<'_>|
     -> Result<(), String> {
        for i in 0..240 {
            stats.pace();
            autoreleasepool(|_| step(stage, d, pads, s, 1. / 120.));
            if i > 4 && !stage.pending() && stage.swapped() {
                let b = stage.board().ok_or("no presented hit map")?;
                if b.gold != d.front.room().current() || !b.cut.is_empty() {
                    return Err(format!(
                        "wrong hit map or clipped type {:?} {:?}",
                        b.gold, b.cut
                    ));
                }
                return Ok(());
            }
            if i > 12
                && !stage.pending()
                && stage
                    .board()
                    .is_some_and(|b| b.gold == d.front.room().current() && b.cut.is_empty())
            {
                return Ok(());
            }
        }
        Err(format!("no complete page {:?}", d.front.room().page))
    };
    step(&mut stage, d, &pads, size, 0.1);
    for p in &mut pads {
        p.pad.buttons = B::SOUTH;
    }
    step(&mut stage, d, &pads, size, 0.4);
    for p in &mut pads {
        p.pad.buttons = 0;
    }
    step(&mut stage, d, &pads, size, 1.6);
    settle(&mut stage, d, &pads, size, &mut step)?;
    if d.front.room().party.seats.len() != 2 {
        return Err("seats missing".into());
    }
    // renderInContext minifies CGImages and IOSurfaces differently. Save
    // both the direct tree and a comparison with the old software sampler.
    // The latter reads the actual shared bytes, never redraws the menu.
    use objc2::{rc::Retained, runtime::AnyObject};
    type Originals = Vec<(Retained<CALayer>, Retained<AnyObject>)>;
    fn cpu_images(layer: &Retained<CALayer>, originals: &mut Originals) -> Result<(), String> {
        use objc2_core_foundation::CFType;
        use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};
        // SAFETY: all contents in this detached test tree are CF objects.
        unsafe {
            if let Some(pixels) = layer.contents() {
                let item = &*std::ptr::from_ref(&*pixels).cast::<CFType>();
                let src = item.downcast_ref::<IOSurfaceRef>().ok_or("not shared")?;
                let (w, h, pitch) = (src.width(), src.height(), src.bytes_per_row());
                if pitch < w * 4
                    || pitch * h > src.alloc_size()
                    || src.pixel_format() != u32::from_be_bytes(*b"BGRA")
                {
                    return Err("bad surface".into());
                }
                let bits=NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(NSBitmapImageRep::alloc(),std::ptr::null_mut(),w as isize,h as isize,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),(w*4) as isize,32).ok_or("bitmap")?;
                if src.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()) != 0 {
                    return Err("lock".into());
                }
                let from =
                    std::slice::from_raw_parts(src.base_address().as_ptr().cast::<u8>(), pitch * h);
                let to = std::slice::from_raw_parts_mut(bits.bitmapData(), w * h * 4);
                for (row, dst) in from.chunks_exact(pitch).zip(to.chunks_exact_mut(4 * w)) {
                    dst.copy_from_slice(&row[..4 * w]);
                    for px in dst.as_chunks_mut::<4>().0 {
                        px.swap(0, 2);
                    }
                }
                if src.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()) != 0 {
                    return Err("unlock".into());
                }
                let image = bits.CGImage().ok_or("copy")?;
                originals.push((layer.clone(), pixels));
                layer.setContents(Some(&*std::ptr::from_ref(&*image).cast::<AnyObject>()));
            }
            if let Some(children) = layer.sublayers() {
                for child in children.iter() {
                    cpu_images(&child, originals)?;
                }
            }
        }
        Ok(())
    }
    let save = |name: &str| -> Result<(), String> {
        // SAFETY: AppKit allocates and owns this fixed-size four-channel bitmap.
        let bits=unsafe{NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(NSBitmapImageRep::alloc(),std::ptr::null_mut(),W as isize,H as isize,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),(W*4) as isize,32)}.ok_or("bitmap")?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bits)
            .ok_or("render")?
            .CGContext();
        CGContext::translate_ctm(Some(&context), 0., H as f64);
        CGContext::scale_ctm(Some(&context), 1., -1.);
        root.renderInContext(&context);
        CGContext::flush(Some(&context));
        // SAFETY: empty options request a default PNG.
        let png = unsafe {
            bits.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }
        .ok_or("PNG")?;
        std::fs::write(out.join(format!("{name}.png")), png.to_vec()).map_err(|e| e.to_string())
    };
    let capture = |name: &str| -> Result<(), String> {
        save(name)?;
        let mut originals = Vec::new();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let result =
            cpu_images(&root, &mut originals).and_then(|_| save(&format!("{name}-readback")));
        println!("{name}: {} shared surfaces", originals.len());
        for (layer, pixels) in originals {
            // SAFETY: restore the very object retained from this private layer.
            unsafe { layer.setContents(Some(&pixels)) };
        }
        CATransaction::commit();
        result
    };
    capture("Lobby")?;
    d.press(Zone::Field(Field::Map));
    step(&mut stage, d, &pads, size, 0.01);
    let old = d.front.room().cursor;
    for buttons in [B::RIGHT, 0, B::RIGHT, 0] {
        pads[0].pad.buttons = buttons;
        step(&mut stage, d, &pads, size, 0.01);
    }
    if d.front.room().cursor != old + 2 {
        return Err(format!("two moves: {old} to {}", d.front.room().cursor));
    }
    let smaller = Surface {
        width: 1536.,
        height: 900.,
        ratio: 2.,
    };
    step(&mut stage, d, &pads, smaller, 0.01);
    settle(&mut stage, d, &pads, smaller, &mut step)?;
    if stage
        .board()
        .unwrap()
        .hits
        .iter()
        .any(|h| h.bounds.max_x() > 1536.)
    {
        return Err("old dimensions".into());
    }
    step(&mut stage, d, &pads, size, 0.01);
    settle(&mut stage, d, &pads, size, &mut step)?;
    d.press(Zone::Close);
    d.press(Zone::Seat(1));
    pads[1].pad.right_trigger = 165;
    step(&mut stage, d, &pads, size, 0.3);
    settle(&mut stage, d, &pads, size, &mut step)?;
    if !d.front.room().inspecting() {
        return Err("expected live controls".into());
    }
    capture("Live")?;
    d.front.menu().unwrap().open(Page::Lobby);
    d.take_outcomes();
    step(&mut stage, d, &pads, size, 0.01);
    pads[0].pad.buttons = B::START;
    step(&mut stage, d, &pads, size, 0.01);
    pads[0].pad.buttons = 0;
    step(&mut stage, d, &pads, size, 0.01);
    if d.take_outcomes()
        .iter()
        .filter(|o| matches!(o, hn_menu::Outcome::Launch(_)))
        .count()
        != 1
    {
        return Err(format!(
            "expected one launch request, page={:?}, notice={}",
            d.front.room().page,
            d.front.room().notice
        ));
    }
    stage.clear();
    // SAFETY: this is our private root, populated only by the presenter.
    if stage.board().is_some() || unsafe { root.sublayers() }.is_some_and(|s| !s.is_empty()) {
        return Err("retired layers".into());
    }
    step(&mut stage, d, &pads, size, 0.01);
    d.quit();
    stage.clear();
    drop(stage);
    println!("joined, double move, resize twice, live, play once, hide and quit");
    Ok(())
}

// Isolate transaction submission from waiting for a page and from CPU painting.
// This deliberately has no orderFront, activation, event loop or window server capture.
pub(super) fn commit(d: &mut Desk, art: &Artwork, out: &Path) -> Result<(), String> {
    use objc2::MainThreadOnly;
    let mut samples = Samples::new()?;
    let _app = NSApplication::sharedApplication(samples.2);
    // SAFETY: designated initializer, main thread, owned until the end of the probe.
    let win = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(samples.2),
            NSRect::new(NSPoint::ZERO, NSSize::new(960., 540.)),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: the retained window is released by Rust, never by a close event.
    unsafe {
        win.setReleasedWhenClosed(false);
    }
    let ratio = win.backingScaleFactor();
    let surface = Surface {
        width: W as f64 / ratio,
        height: H as f64 / ratio,
        ratio,
    };
    win.setContentSize(NSSize::new(surface.width, surface.height));
    let view = win.contentView().ok_or("content view")?;
    view.setWantsLayer(true);
    let root = view.layer().ok_or("backing layer")?;
    if win.isVisible() || view.bounds().size != NSSize::new(surface.width, surface.height) {
        return Err("hidden window geometry".into());
    }
    eprintln!(
        "hidden={} backing={} size={:?}",
        !win.isVisible(),
        ratio,
        view.bounds().size
    );
    CATransaction::flush();
    let mut stage = Presentation::new(art);
    let mut pads = devices(2);
    let mut now = 1.;
    d.pads(&pads[..1], now);
    pads[0].pad.buttons = B::SOUTH;
    d.pads(&pads[..1], now + 0.4);
    pads[0].pad.buttons = 0;
    now += 2.;
    d.pads(&pads[..1], now);
    let mut present =
        |label: &str, d: &mut Desk, pads: &[Device], now: &mut f64| -> Result<(), String> {
            for i in 0..360 {
                samples.pace();
                *now += 1. / 120.;
                let (swapped, work, commit, flush) = autoreleasepool(|_| {
                    d.pads(pads, *now);
                    let pressed = d.take_pressed();
                    let start = Instant::now();
                    CATransaction::begin();
                    stage.tick(&root, d, surface, i == 0, pressed);
                    let end = Instant::now();
                    CATransaction::commit();
                    let submit = Instant::now();
                    CATransaction::flush();
                    (
                        stage.swapped(),
                        end.duration_since(start),
                        submit.duration_since(end),
                        submit.elapsed(),
                    )
                });
                if win.isVisible() {
                    return Err("visible".into());
                }
                if swapped && !stage.pending() {
                    samples.add(label, (commit + flush).as_secs_f64() * 1000.);
                    samples.add(&format!("{label}-flush"), flush.as_secs_f64() * 1000.);
                    samples.add(
                        &format!("{label}-including-swap"),
                        (work + commit + flush).as_secs_f64() * 1000.,
                    );
                    return Ok(());
                }
            }
            Err(format!("no swap for {label}"))
        };
    present("lobby", d, &pads[..1], &mut now)?;
    for _ in 0..12 {
        d.front.menu().unwrap().open(Page::Chooser(Field::Map));
        present("page", d, &pads[..1], &mut now)?;
        d.front.menu().unwrap().open(Page::Lobby);
        present("lobby", d, &pads[..1], &mut now)?;
        d.pads(&pads, now + 0.01);
        pads[1].pad.buttons = B::SOUTH;
        now += 0.04;
        d.pads(&pads, now);
        pads[1].pad.buttons = 0;
        if d.front.room().party.seats.len() != 2 {
            return Err("join".into());
        }
        present("join", d, &pads, &mut now)?;
        d.press(Zone::Seat(1));
        now += 0.25;
        pads[1].pad.right_trigger = 165;
        present("live", d, &pads, &mut now)?;
        if !d.front.room().inspecting() {
            return Err("controls".into());
        }
        pads[1].pad.right_trigger = 0;
        d.front.menu().unwrap().open(Page::Lobby);
        present("lobby", d, &pads, &mut now)?;
        d.front.menu().unwrap().party.remove(1, now);
        present("leave", d, &pads[..1], &mut now)?;
    }
    stage.clear();
    CATransaction::flush();
    samples.report(out)
}
