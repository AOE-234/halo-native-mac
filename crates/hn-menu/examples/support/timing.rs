//! Measures the work up through the Core Animation transaction without a window.
//! Also flatten one actual layer tree to a bitmap so the geometry can be checked.
use super::*;
use hn_menu::ui::Layers;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use std::{path::Path, time::Instant};
fn cpu() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: this is writable storage for the process CPU clock.
    if unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) } != 0 {
        return f64::NAN;
    }
    t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
}
fn series(label: &str, n: usize, mut run: impl FnMut(usize)) {
    let mut times = vec![];
    let used = cpu();
    for i in 0..n {
        let start = Instant::now();
        autoreleasepool(|_| run(i));
        times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    let cost = (cpu() - used) * 1000. / n as f64;
    times.sort_by(f64::total_cmp);
    println!(
        "{label} n={n}, median {:.3} ms, p95 {:.3} ms, CPU {:.4} ms/frame ({:.2}% of a core at 120 Hz)",
        times[n / 2],
        times[n * 95 / 100],
        cost,
        cost * 12.
    );
}
pub(super) fn measure(desk: &mut Desk, art: &mut Artwork, out: &Path) -> Result<(), String> {
    if let Some(folder) = std::env::var_os("HN_HALO_FOLDER") {
        let collection =
            std::path::PathBuf::from(folder).join("Library/Halo The Master Chief Collection");
        for pass in ["first", "warm"] {
            let began = Instant::now();
            let fits = hn_menu::Fits::read(&collection, desk.places.private(), hn_menu::ENGINES);
            println!(
                "Compatibility {pass} {:.1} ms {:?}",
                began.elapsed().as_secs_f64() * 1000.,
                fits.known()
            );
        }
    }
    let mut pads = devices(4);
    for (i, p) in pads.iter_mut().enumerate() {
        p.pad.buttons = B::START;
        p.twin = i;
    }
    desk.pads(&pads, 1.);
    for d in &mut pads {
        d.pad.buttons = 0;
    }
    desk.pads(&pads, 3.);
    desk.pads(&pads, 4.);
    let (w, h) = (3840, 2160);
    // SAFETY: AppKit allocates a packed bitmap, kept on the caller's thread.
    let bitmap=unsafe{NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(NSBitmapImageRep::alloc(),std::ptr::null_mut(),w,h,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),w*4,32)}.ok_or("No bitmap")?;
    let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
        .ok_or("No context")?
        .CGContext();
    let previous = NSGraphicsContext::currentContext();
    let flipped = NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true);
    NSGraphicsContext::setCurrentContext(Some(&flipped));
    CGContext::translate_ctm(Some(&cg), 0., h as f64);
    CGContext::scale_ctm(Some(&cg), 1., -1.);
    let draw = |d: &Desk, a: &mut Artwork| {
        let board = d.draw(a, w as f64, h as f64);
        CGContext::flush(Some(&cg));
        assert!(
            board.cut.is_empty() && board.smallest >= 22.,
            "{:?}",
            board.cut
        );
    };
    let save = |name: &str| -> Result<(), String> {
        CGContext::flush(Some(&cg));
        // SAFETY: empty options select PNG defaults.
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }
        .ok_or("No PNG")?;
        std::fs::write(out.join(name), data.to_vec()).map_err(|e| e.to_string())
    };
    let turn = |p: &mut [Device], i: usize| {
        for (j, d) in p.iter_mut().enumerate() {
            let a = i as f64 * 0.17 + j as f64;
            d.pad.left_x = (a.cos() * 18000.) as i16;
            d.pad.left_y = (a.sin() * 18000.) as i16;
            d.pad.right_x = (a.sin() * 19999.) as i16;
            d.pad.right_y = (a.cos() * 27500.) as i16;
        }
    };
    draw(desk, art);
    series("full bitmap", 20, |i| {
        turn(&mut pads, i);
        desk.pads(&pads, 5. + i as f64 / 120.);
        draw(desk, art);
    });
    let pages = |d: &mut Desk, a: &mut Artwork, i: usize| {
        if i.is_multiple_of(2) {
            d.press(Zone::Field(Field::Map))
        } else {
            d.press(Zone::Close)
        }
        draw(d, a);
    };
    series("pages before prefetch", 10, |i| pages(desk, art, i));
    let until = Instant::now();
    while until.elapsed().as_secs_f64() < 2. {
        art.prefetch(desk.front.room(), w as usize, h as usize);
        if art.prepared_for_map(desk.front.room()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    println!(
        "Prepared in {:.1} ms, ready {}",
        until.elapsed().as_secs_f64() * 1000.,
        art.prepared_for_map(desk.front.room())
    );
    series("pages with prefetch", 10, |i| pages(desk, art, i));
    let parent = CALayer::layer();
    parent.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(w as f64, h as f64)));
    parent.setGeometryFlipped(true);
    let mut layers = Layers::default();
    layers.compose(&parent, desk.front.room(), art, w as f64, h as f64, 1.);
    series("pages with layers", 30, |i| {
        if i.is_multiple_of(2) {
            desk.press(Zone::Field(Field::Map))
        } else {
            desk.press(Zone::Close)
        }
        art.prefetch(desk.front.room(), w as usize, h as usize);
        layers.compose(&parent, desk.front.room(), art, w as f64, h as f64, 1.);
        draw(desk, art);
        CATransaction::flush();
    });
    desk.press(Zone::Field(Field::Map));
    layers.compose(&parent, desk.front.room(), art, w as f64, h as f64, 1.);
    // Writing a PNG takes a snapshot of the bitmap rep. Use a separate rep
    // for this intermediate image so that the final layers remain observable.
    let grid = autoreleasepool(|_| super::paint(art, desk, Format::Picture))?;
    std::fs::write(out.join("grid.png"), grid).map_err(|e| e.to_string())?;
    desk.press(Zone::Close);
    layers.compose(&parent, desk.front.room(), art, w as f64, h as f64, 1.);
    let mut ok = true;
    let mut frame = 6.;
    let mut push = |d: &mut Desk, p: &[Device]| {
        frame += 1. / 120.;
        d.pads(p, frame);
        let dirty = d.take_card_changes()
            | d.take_changed()
            | art.prefetch(d.front.room(), w as usize, h as usize);
        if dirty {
            ok &= layers.update(&parent, d.front.room(), art, w as f64, h as f64, 1.);
            CATransaction::flush();
        }
    };
    push(desk, &pads);
    series("four moving", 480, |i| {
        turn(&mut pads, i);
        push(desk, &pads);
    });
    series("press and release", 40, |i| {
        pads[0].pad.buttons = if i.is_multiple_of(2) { B::WEST } else { 0 };
        push(desk, &pads);
    });
    for d in &mut pads {
        d.pad = Default::default();
    }
    for _ in 0..130 {
        push(desk, &pads);
    }
    series("idle", 1000, |_| push(desk, &pads));
    turn(&mut pads, 90);
    pads[0].pad.buttons = B::WEST;
    push(desk, &pads);
    if !ok {
        return Err("No layers".into());
    }
    draw(desk, art);
    parent.renderInContext(&cg);
    CGContext::flush(Some(&cg));
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    save("layers.png")
}
