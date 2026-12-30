//! Offscreen controller study. The fourth argument switches stdout from stills to raw RGBA frames.
use hn_input::Kind;
use hn_menu::{
    Charge, CollectionData, Control as B, Device, MatchPlan,
    ui::{
        Artwork,
        live::{self, Stage},
    },
};
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::*;
use objc2_core_graphics::CGContext;
use objc2_foundation::NSDictionary;
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};

fn devices(n: usize) -> Vec<Device> {
    [Kind::Xbox, Kind::DualSense, Kind::SwitchPro, Kind::JoyCons]
        .into_iter()
        .take(n)
        .enumerate()
        .map(|(place, k)| Device {
            place,
            name: k.name().into(),
            kind: Some(k),
            battery: Some(Charge {
                percent: [82, 64, 78, 53][place],
                charging: false,
            }),
            ..Default::default()
        })
        .collect()
}

fn scene(n: usize, which: Option<usize>, same: bool) -> Result<Stage, String> {
    let mut stage = Stage::default();
    let mut devices = devices(n);
    if same {
        for (i, d) in devices.iter_mut().enumerate() {
            d.kind = Some(Kind::Xbox);
            d.name = Kind::Xbox.name().into();
            d.twin = i;
        }
    }
    stage.step(&devices);
    let joined = if same { n } else { n.min(3) };
    for d in &mut devices[..joined] {
        d.pad.buttons = B::START;
    }
    stage.step(&devices);
    for d in &mut devices {
        d.pad.buttons = 0;
    }
    for _ in 0..80 {
        stage.step(&devices);
    }
    if n > 0 {
        let p = &mut devices[0].pad;
        p.left_x = 23000;
        p.left_y = 19400;
        p.right_trigger = 195;
        if which.is_some() || n == 4 {
            p.buttons = B::SOUTH | B::LB;
            p.right_x = -15600;
            p.right_y = -21200;
        }
        if n == 2 && which.is_none() {
            p.buttons = B::WEST;
        }
        let p = &mut devices[1].pad;
        if n == 4 || which.is_some() {
            p.buttons = B::NORTH | B::WEST | B::UP;
            p.right_x = 24100;
            p.right_y = 11500;
            p.left_trigger = 145;
        }
        if n == 4 {
            devices[2].pad.buttons = B::EAST | B::RIGHT;
            devices[2].pad.right_trigger = 255;
            devices[3].pad.left_x = -24600;
            devices[3].pad.left_y = -12500;
            devices[3].pad.buttons = if same { B::NORTH | B::RB } else { 0 };
            if same {
                devices[0].pad.buttons = B::SOUTH;
                devices[1].pad.buttons = B::WEST;
            }
        }
    }
    stage.step(&devices);
    if same {
        stage.focus = Some(3);
    }
    if stage.joined() != joined {
        return Err("Unexpected join state".into());
    }
    Ok(stage)
}

fn sample(frame: i32) -> Vec<Device> {
    let mut d = devices(match frame {
        0..30 => 0,
        30..222 => 1,
        222..310 => 2,
        _ => 3,
    });
    if d.is_empty() {
        return d;
    }
    let ramp = |start: i32, duration: i32| {
        let t = (f64::from(frame - start) / duration as f64).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let pulse = |start, stop, rise| ramp(start, rise) * (1. - ramp(stop, rise));
    let p = &mut d[0].pad;
    let circle = |start: i32, duration: i32, dir: f64| {
        let angle = dir * (frame - start) as f64 / duration as f64 * std::f64::consts::TAU;
        let amplitude = pulse(start, start + duration, 10) * 31760.;
        (
            (angle.cos() * amplitude) as i16,
            (angle.sin() * amplitude) as i16,
        )
    };
    (p.left_x, p.left_y) = circle(45, 29, 1.);
    if frame >= 100 {
        (p.left_x, p.left_y) = circle(105, 69, -1.);
    }
    (p.right_x, p.right_y) = circle(128, 60, 1.);
    if frame >= 270 {
        let t = pulse(282, 383, 12);
        p.left_x = (t * 25400.) as i16;
        p.left_y = (t * 17400.) as i16;
    }
    if frame >= 430 {
        (p.left_x, p.left_y) = circle(443, 84, 1.);
        (p.right_x, p.right_y) = circle(466, 81, -1.);
    }
    for (start, len, buttons) in [
        (83, 8, B::START),
        (100, 7, B::START),
        (120, 9, B::WEST),
        (137, 9, B::NORTH),
        (155, 8, B::WEST | B::NORTH),
        (170, 11, B::LB),
        (203, 10, B::RB),
        (250, 10, B::WEST),
        (295, 8, B::NORTH),
        (367, 13, B::WEST),
        (395, 8, B::UP),
        (420, 7, B::SOUTH),
        (438, 7, B::SOUTH | B::LEFT_CLICK),
        (449, 8, B::EAST),
        (460, 8, B::WEST | B::NORTH),
        (472, 9, B::UP | B::RIGHT_CLICK),
        (485, 8, B::RIGHT | B::RB),
        (496, 8, B::DOWN | B::LB),
        (507, 9, B::LEFT),
        (520, 9, B::VIEW),
        (534, 8, B::START),
        (548, 8, B::SOUTH | B::WEST),
        (560, 8, B::NORTH | B::EAST),
        (697, 53, B::START),
        (786, 9, B::RIGHT),
        (863, 38, B::RIGHT_CLICK),
    ] {
        if (start..start + len).contains(&frame) {
            p.buttons |= buttons;
        }
    }
    p.left_trigger = (255. * (pulse(580, 645, 47) + pulse(807, 837, 16))) as u8;
    p.right_trigger = (255. * (pulse(156, 186, 16) + pulse(467, 491, 10))) as u8;
    if frame >= 222 {
        let q = &mut d[1].pad;
        (q.right_x, q.right_y) = circle(232, 24, -1.);
        if (266..277).contains(&frame) {
            q.buttons = B::START;
        }
        if (294..303).contains(&frame) || (380..388).contains(&frame) {
            q.buttons = B::WEST | B::NORTH;
        }
        q.right_trigger = (255. * pulse(331, 356, 15)) as u8;
    }
    if frame >= 310 {
        let s = &mut d[2].pad;
        (s.right_x, s.right_y) = circle(326, 18, -1.);
        if (354..366).contains(&frame) {
            s.buttons = B::START;
        }
        if (383..393).contains(&frame) {
            s.buttons = B::NORTH;
        }
    }
    d
}
fn paint(
    art: &Artwork,
    plan: &MatchPlan,
    stage: &Stage,
    selected: Option<usize>,
    video: bool,
) -> Result<Vec<u8>, String> {
    let (w, h) = if video { (1920, 1080) } else { (3840, 2160) };
    // SAFETY: AppKit owns this single packed RGBA plane. The context never leaves the main thread.
    let bitmap=unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),std::ptr::null_mut(),w,h,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),w*4,32)
    }.ok_or("No bitmap")?;
    let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
        .ok_or("No context")?
        .CGContext();
    let previous = NSGraphicsContext::currentContext();
    let flipped = NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true);
    NSGraphicsContext::setCurrentContext(Some(&flipped));
    CGContext::translate_ctm(Some(&cg), 0., h as f64);
    CGContext::scale_ctm(Some(&cg), 1., -1.);
    let result = stage.draw(art, plan, selected, w as f64);
    CGContext::flush(Some(&cg));
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    result?;
    if video {
        // SAFETY: exactly the bytes requested above, flushed and copied before releasing the bitmap.
        let data = unsafe { std::slice::from_raw_parts(bitmap.bitmapData(), (h * w * 4) as usize) };
        return Ok(data.to_vec());
    }
    // SAFETY: empty options request the default PNG.
    let bytes = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("PNG")?;
    Ok(bytes.to_vec())
}
/// Run the same input path as the film. A short press must never turn into
/// an exit, a settings change or a match while someone is finding their pad.
fn check_holds() -> Result<(), String> {
    let mut stage = Stage::default();
    let mut d = devices(2);
    stage.step(&d);
    for p in &mut d {
        p.pad.buttons = B::START;
    }
    stage.step(&d);
    for p in &mut d {
        p.pad.buttons = 0;
    }
    for i in 1..=120 {
        d[0].pad.buttons = match i % 4 {
            1 => B::WEST,
            3 => B::NORTH,
            _ => 0,
        };
        d[1].pad.buttons = if i == 52 { B::START } else { 0 };
        stage.step(&d);
        if stage.joined() != 2 || stage.test || stage.change != 0 || stage.start_requested {
            return Err(format!("Lobby echo failed at {i}"));
        }
    }
    for bit in [B::UP, 0, B::SOUTH, 0] {
        d[0].pad.buttons = bit;
        stage.step(&d);
    }
    for i in 0..120 {
        d[0].pad.buttons = if i % 2 == 0 { hn_input::button::ALL } else { 0 };
        stage.step(&d);
        if !stage.test || stage.change != 0 || stage.start_requested {
            return Err(format!("Test tap changed page at {i}"));
        }
    }
    for i in 1..=48 {
        d[0].pad.buttons = B::EAST;
        stage.step(&d);
        if stage.test != (i < 48) {
            return Err(format!("Early or missing exit at {i}"));
        }
    }
    eprintln!(
        "Two seconds each of lobby X/Y and test taps, second-player double tap, 48-frame exit passed."
    );
    Ok(())
}
fn main() -> Result<(), String> {
    check_holds()?;
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let res = args.next().ok_or("Resources")?;
    let mut art = Artwork::new(&res)?;
    live::prepare(&mut art, &args.next().ok_or("Photographs")?)?;
    let out = args.next().ok_or("Destination")?;
    let mut plan = MatchPlan::new(
        CollectionData::load(res.join("Content.json"))?,
        Default::default(),
        None,
        Default::default(),
    );
    if plan.game().id != "halo3"
        || plan.mode().id != "slayer"
        || !plan.rule().detail.contains("25 points to win")
    {
        return Err("Check match".into());
    }
    let option = args.next();
    if option.as_deref() == Some(std::path::Path::new("idle")) {
        let mut stage = Stage::default();
        for f in 1..=1020 {
            stage.step(&[]);
            if [480, 660, 840, 1020].contains(&f) {
                let bytes = autoreleasepool(|_| paint(&art, &plan, &stage, None, false))?;
                std::fs::write(out.join(format!("idle-{f}.png")), bytes)
                    .map_err(|e| e.to_string())?;
            }
        }
    } else if option.is_some() {
        let mut stage = Stage::default();
        let mut stream = io::stdout().lock();
        let mut seen = 0;
        for frame in 0..948 {
            let pads = sample(frame);
            if let Some(d) = pads.first() {
                seen |= d.pad.buttons;
            }
            stage.step(&pads);
            if stage.change != 0 {
                plan.step_game(stage.change);
            }
            if stage.start_requested
                || stage.test != (frame >= 420)
                || (plan.game().id == "groundhog") != (170..203).contains(&frame)
                || stage.joined()
                    != usize::from(frame >= 83)
                        + usize::from(frame >= 266)
                        + usize::from(frame >= 354)
            {
                return Err(format!("Unexpected join at {frame}"));
            }
            let bytes =
                autoreleasepool(|_| paint(&art, &plan, &stage, stage.test.then_some(0), true))?;
            stream.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        if seen != hn_input::button::ALL {
            return Err("Missing button".into());
        }
        eprintln!("948 frames, three joins, all {seen:#06x} button bits.");
    } else {
        for (name, n, which) in [
            ("1 Two players", 2, None),
            ("2 Four Xbox controllers", 4, None),
            ("3 Four makes", 4, None),
            ("4 Turn on a controller", 0, None),
            ("5 Xbox", 2, Some(0)),
            ("6 DualSense", 2, Some(1)),
        ] {
            let stage = scene(n, which, name.starts_with('2'))?;
            let bytes = autoreleasepool(|_| paint(&art, &plan, &stage, which, false))?;
            std::fs::write(out.join(format!("{name}.png")), bytes).map_err(|e| e.to_string())?;
            eprintln!("{name}, {} joined, all text fits", stage.joined());
        }
    }
    Ok(())
}
