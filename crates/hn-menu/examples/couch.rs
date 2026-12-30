//! Offscreen menu tests. Only the commit probe creates a window. It is never shown.
#[path = "support/pages.rs"]
mod pages;
#[path = "support/timing.rs"]
mod timing;
use hn_input::Kind;
use hn_menu::{
    Charge, CollectionData, Control as B, Desk, Device, MatchField as Field, Places, Report,
    Screen, ScreenPage as Page, Zone, ui::Artwork,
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

enum Format {
    Picture,
    Film,
    Laptop,
}
fn paint(art: &mut Artwork, desk: &Desk, format: Format) -> Result<Vec<u8>, String> {
    snapshot(art, desk, format, false)
}
fn snapshot(
    art: &mut Artwork,
    desk: &Desk,
    format: Format,
    layered: bool,
) -> Result<Vec<u8>, String> {
    let (w, h) = match format {
        Format::Picture => (3840, 2160),
        Format::Film => (1920, 1080),
        Format::Laptop => (3024, 1964),
    };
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
    let mut layers = hn_menu::ui::Layers::default();
    let root = layered.then(|| {
        let root = objc2_quartz_core::CALayer::layer();
        root.setFrame(objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::ZERO,
            objc2_foundation::NSSize::new(w as f64, h as f64),
        ));
        root.setGeometryFlipped(true);
        layers.compose(&root, desk.front.room(), art, w as f64, h as f64, 1.);
        root
    });
    let board = desk.draw(art, w as f64, h as f64);
    if let Some(root) = root {
        root.renderInContext(&cg);
    }
    CGContext::flush(Some(&cg));
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    if board.smallest < 22. || !board.cut.is_empty() || board.gold != desk.front.room().current() {
        return Err(format!(
            "Unexpected {:?} type size {} cut {:?} gold {:?} expected {:?}",
            desk.front.room().page,
            board.smallest,
            board.cut,
            board.gold,
            desk.front.room().current()
        ));
    }
    if matches!(format, Format::Laptop) {
        return Ok(vec![]);
    }
    if matches!(format, Format::Film) {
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

fn sample(n: usize) -> Vec<Device> {
    let count = match n {
        0..30 => 0,
        30..84 => 1,
        84..160 => 2,
        160..196 => 3,
        _ => 4,
    };
    let mut p = devices(count);
    if p.is_empty() {
        return p;
    }
    let one = &mut p[0].pad;
    if (35..56).contains(&n) || (157..202).contains(&n) {
        let a = n as f64 * 0.21;
        one.right_x = (a.cos() * 19500.) as i16;
        one.right_y = (a.sin() * 28500.) as i16;
    }
    one.buttons = match n {
        58..63 => B::START,
        65..68 => B::START,
        128..138 | 212..233 => B::WEST,
        242..246 | 255..259 | 353..357 => B::RIGHT,
        267..271 | 365..369 => B::SOUTH,
        330..334 => B::EAST,
        340..344 => B::EAST,
        391..395 => B::RIGHT,
        417..421 => B::SOUTH,
        _ => 0,
    };
    if (119..139).contains(&n) {
        one.right_trigger = 190;
        one.left_x = 12500;
        one.left_y = 10000;
    }
    if count > 1 {
        p[1].pad.buttons = match n {
            99..104 => B::SOUTH,
            150..157 | 216..229 => B::WEST | B::NORTH,
            _ => 0,
        };
        if (212..236).contains(&n) {
            p[1].pad.left_trigger = 142;
        }
    }
    if count > 2 {
        p[2].pad.buttons = match n {
            178..183 => B::EAST,
            218..233 => B::WEST,
            _ => 0,
        };
        if (211..235).contains(&n) {
            p[2].pad.right_trigger = 255;
        }
    }
    if count > 3 {
        p[3].pad.buttons = match n {
            205..208 => B::START,
            220..230 => B::NORTH,
            _ => 0,
        };
        if (213..235).contains(&n) {
            p[3].pad.left_x = -12000;
            p[3].pad.left_y = -13200;
        }
    }
    p
}
fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let res = args.next().ok_or("Resources")?;
    let out = args.next().ok_or("Pictures folder")?;
    let scratch = args.next().ok_or("New private folder")?;
    let option = args.next();
    let video = option.is_some();
    std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
    let places = if option.as_deref() == Some(std::path::Path::new("stage")) {
        let fixture = PathBuf::from(env::var_os("HN_HALO_FOLDER").ok_or("HN_HALO_FOLDER")?);
        Places::open(
            &scratch,
            &fixture.join("Library/Halo The Master Chief Collection"),
        )?
    } else {
        Places::open(&scratch, &res)?
    };
    let mut art = Artwork::new(&res)?;
    for key in [
        "mode-slayer",
        "xbox",
        "ps-cut",
        "switch_pro",
        "joycon1_pair",
        "wide-map-81",
    ] {
        if art.image(key).is_none() {
            return Err(format!("Missing {key}"));
        }
    }
    let mut desk = Desk::new(
        CollectionData::load(res.join("Content.json"))?,
        places,
        Screen {
            width: 3840,
            height: 2160,
            hz: 120,
        },
        0.,
    );
    if option.as_deref() == Some(std::path::Path::new("pages")) {
        return pages::measure(&mut desk, &mut art, &out);
    }
    desk.line(&Report::WarmUp.to_line(), 0.)?;
    desk.line(&Report::Ready.to_line(), 0.)?;
    desk.press(Zone::SetUp);
    desk.take_outcomes();
    if let Some(kind) = option.as_ref().and_then(|p| p.to_str())
        && matches!(kind, "friends" | "friends-film")
    {
        return friends(&mut desk, &mut art, &out, kind == "friends-film");
    }
    if option.as_deref() == Some(std::path::Path::new("commit")) {
        return autoreleasepool(|_| pages::commit(&mut desk, &art, &out));
    }
    if option.as_deref() == Some(std::path::Path::new("stage")) {
        return pages::walk(&mut desk, &art, &out);
    }
    if option.as_deref() == Some(std::path::Path::new("smooth")) {
        let mut pads = devices(2);
        desk.pads(&pads, 0.3);
        for pad in &mut pads {
            pad.pad.buttons = B::SOUTH;
        }
        desk.pads(&pads, 0.5);
        for pad in &mut pads {
            pad.pad.buttons = 0;
        }
        desk.pads(&pads, 1.8);
        let there = pads
            .iter()
            .map(|p| hn_input::DeviceStatus {
                id: hn_input::DeviceId::made_up(p.place as u64 + 1),
                player: Some(p.place),
                kind: p.kind(),
                name: p.name.clone(),
                presses: 1,
                ..hn_input::DeviceStatus::made_up()
            })
            .collect();
        desk.controllers(there, hn_input::pairing::Bluetooth::On);
        desk.press(Zone::Connect);
        save(&mut art, &desk, &out, "Connect")?;
        desk.press(Zone::Close);
        desk.set_away(true);
        save(&mut art, &desk, &out, "Behind another app")?;
        desk.set_away(false);
        for live in [false, true] {
            if live {
                desk.press(Zone::Seat(1));
                pads[1].pad.right_trigger = 165;
                desk.pads(&pads, 2.3);
            }
            let mut layered_art = Artwork::new(&res)?;
            let bytes =
                autoreleasepool(|_| snapshot(&mut layered_art, &desk, Format::Picture, true))?;
            std::fs::write(
                out.join(if live {
                    "Live controls.png"
                } else {
                    "PlayStation lobby.png"
                }),
                bytes,
            )
            .map_err(|e| e.to_string())?;
        }
        let r = desk.front.menu().ok_or("lobby")?;
        r.open(Page::Lobby);
        r.in_game = true;
        r.show_menu = true;
        r.seat = 1;
        r.open(Page::Controls);
        return save(&mut art, &desk, &out, "Match controls");
    }
    if option.as_deref() == Some(std::path::Path::new("menus")) {
        return menus(&mut desk, &mut art, &out);
    }
    if option.as_deref() == Some(std::path::Path::new("first")) {
        return first_controller(&mut desk, &mut art);
    }
    if option.as_deref() == Some(std::path::Path::new("timing")) {
        return timing::measure(&mut desk, &mut art, &out);
    }
    if let Some(kind) = option.as_ref().and_then(|p| p.to_str())
        && matches!(kind, "built" | "tour")
    {
        return tour(&mut desk, &mut art, &out, kind == "tour");
    }
    let mut stream = io::stdout().lock();
    let initial = desk.front.room().plan.saved();
    for n in 0..450 {
        let pads = sample(n);
        desk.pads(&pads, n as f64 / 30.);
        let r = desk.front.room();
        let joined = [58, 99, 178, 205]
            .into_iter()
            .filter(|&join| n >= join)
            .count();
        let page = match n {
            267..330 => Page::Chooser(Field::Mode),
            365..417 => Page::Chooser(Field::Map),
            _ => Page::Lobby,
        };
        if r.is_starting()
            || r.in_game
            || r.party.connected() != joined
            || r.page != page
            || (r.plan.saved() == initial) != (n < 417)
        {
            return Err(format!(
                "frame {n}: {:?} focused {:?}, {} players, {}",
                r.page,
                r.current(),
                r.party.connected(),
                r.plan.level().name
            ));
        }
        if n == 365 && r.actions().first() != Some(&Zone::Random) {
            return Err("Missing Surprise me".into());
        }
        if video {
            let bytes = autoreleasepool(|_| paint(&mut art, &desk, Format::Film))?;
            stream.write_all(&bytes).map_err(|e| e.to_string())?;
        } else if let Some(name) = match n {
            22 => Some("2 Turn on a controller"),
            131 => Some("1 Two players"),
            222 => Some("3 Four players"),
            306 => Some("4 Choose a mode"),
            386 => Some("5 Choose a map"),
            _ => None,
        } {
            autoreleasepool(|_| paint(&mut art, &desk, Format::Laptop))?;
            let bytes = autoreleasepool(|_| paint(&mut art, &desk, Format::Picture))?;
            std::fs::write(out.join(format!("{name}.png")), bytes).map_err(|e| e.to_string())?;
            eprintln!("{name}  {page:?}, {joined} players");
        }
    }
    eprintln!(
        "450 polls, four joins, mode and map, now {}",
        desk.front.room().plan.level().name
    );
    Ok(())
}

fn tour(
    desk: &mut Desk,
    art: &mut Artwork,
    out: &std::path::Path,
    film: bool,
) -> Result<(), String> {
    let mut stream = io::stdout().lock();
    for n in 0..656 {
        let mut pads = devices(2);
        let one = &mut pads[0].pad;
        one.buttons = match n {
            1..5 => B::START,
            45..59 => B::WEST | B::LEFT_CLICK,
            68..72 => B::DOWN,
            80..85 | 193..197 | 475..479 => B::SOUTH,
            108..119 => B::LB | B::SOUTH,
            132..162 => B::START,
            165..169 | 174..178 | 183..187 => B::DOWN,
            249..280 | 289..293 | 456..460 => B::EAST,
            465..469 => B::LEFT,
            516..521 => B::EAST,
            536..548 => B::LB,
            605..610 => B::RB,
            _ => 0,
        };
        if (40..61).contains(&n) || (98..128).contains(&n) {
            one.right_trigger = 195;
            one.left_x = 18200;
            one.left_y = 17300;
            one.right_x = -16800;
            one.right_y = -21300;
        }
        let two = &mut pads[1].pad;
        two.buttons = match n {
            5..9 => B::SOUTH,
            305..309 => B::DOWN,
            317..321 => B::RIGHT,
            329..333 => B::SOUTH,
            351..371 => B::UP | B::NORTH | B::WEST,
            387..419 => B::EAST,
            _ => 0,
        };
        if (350..375).contains(&n) {
            two.right_x = 24400;
            two.right_y = 12600;
            two.left_trigger = 145;
        }
        if (420..460).contains(&n) {
            pads[0].pad.buttons = if (430..434).contains(&n) { B::EAST } else { 0 };
        }
        let now = 1. + n as f64 / 30.;
        desk.pads(&pads, now);
        if n == 200 {
            desk.key(0, true, "a");
            desk.key(37, false, "l");
            desk.key(34, false, "i");
        }
        if n == 222 {
            desk.key(36, false, "");
        }
        let room = desk.front.room();
        if room.is_starting() || room.in_game {
            return Err(format!("Unexpected Play at {n}"));
        }
        let still = match n {
            45 => Some(("1 Two players", Page::Lobby)),
            111 => Some(("2 Xbox", Page::Controls)),
            211 => Some(("4 Name", Page::Keyboard)),
            359 => Some(("3 DualSense", Page::Controls)),
            494 => Some(("5 Match setup", Page::More)),
            578 => Some(("7 Lockdown", Page::Lobby)),
            _ => None,
        };
        if let Some((name, page)) = still {
            eprintln!(
                "{n} {name} {:?} {:?} {} {}",
                room.page,
                room.current(),
                room.plan.level().name,
                room.called(0)
            );
            if room.page != page
                || page == Page::Controls && !room.testing()
                || n == 578 && room.plan.level().name != "Lockdown"
            {
                return Err(format!("Unexpected page at {n}"));
            }
            if !film {
                save(art, desk, out, name)?;
            }
        }
        if film {
            let bytes = autoreleasepool(|_| paint(art, desk, Format::Film))?;
            stream.write_all(&bytes).map_err(|e| e.to_string())?;
        }
    }
    if !film {
        let places = desk.places.clone();
        let mut empty = Desk::new(desk.front.room().plan.data.clone(), places, desk.screen, 0.);
        empty.line(&Report::WarmUp.to_line(), 0.)?;
        empty.line(&Report::Ready.to_line(), 0.)?;
        empty.pads(&[], 0.);
        empty.controllers(vec![], hn_input::pairing::Bluetooth::On);
        empty.pads(&[], 4.2);
        empty.controllers(vec![], hn_input::pairing::Bluetooth::On);
        empty.pads(&[], 8.1);
        empty.controllers(vec![], hn_input::pairing::Bluetooth::On);
        save(art, &empty, out, "6 Pairing")?;
    }
    Ok(())
}
fn save(art: &mut Artwork, desk: &Desk, out: &std::path::Path, name: &str) -> Result<(), String> {
    for kind in [Format::Laptop, Format::Film] {
        autoreleasepool(|_| paint(art, desk, kind))?;
    }
    let bytes = autoreleasepool(|_| paint(art, desk, Format::Picture))?;
    std::fs::write(out.join(format!("{name}.png")), bytes).map_err(|e| e.to_string())
}

fn first_controller(desk: &mut Desk, art: &mut Artwork) -> Result<(), String> {
    use hn_input::{DeviceId, DeviceStatus, Transport, pairing::Bluetooth};
    let mut out = io::stdout().lock();
    let mut pads = devices(1);
    let mut pad = DeviceStatus {
        id: DeviceId::made_up(1),
        name: Kind::Xbox.name().into(),
        kind: Kind::Xbox,
        transport: Transport::Bluetooth,
        player: Some(0),
        ..DeviceStatus::made_up()
    };
    for frame in 0..252 {
        let now = frame as f64 / 30.;
        let present = frame >= 150;
        if (162..186).contains(&frame) {
            let phase = (frame as f64 - 162.) * 0.14;
            pads[0].pad.left_x = (phase.sin() * 24000.) as i16;
            pads[0].pad.left_y = (phase.sin() * 14500.) as i16;
        } else {
            pads[0].pad.left_x = 0;
            pads[0].pad.left_y = 0;
        }
        pads[0].pad.buttons = if (193..201).contains(&frame) {
            B::SOUTH
        } else {
            0
        };
        pad.presses = u32::from(frame >= 193);
        desk.pads(if present { &pads } else { &[] }, now);
        desk.controllers(
            if present { vec![pad.clone()] } else { vec![] },
            Bluetooth::On,
        );
        let room = desk.front.room();
        if (present && room.page != Page::Lobby)
            || room.party.seats.len() != usize::from(frame >= 193)
            || room.waiting_pads().len() != usize::from((150..193).contains(&frame))
            || room.in_game
            || room.is_starting()
        {
            return Err(format!(
                "Unexpected opening at {frame}: {:?}, {} seats",
                room.page,
                room.party.seats.len()
            ));
        }
        if matches!(frame, 0 | 149 | 150 | 175 | 193 | 230) {
            eprintln!(
                "Frame {frame}: {:?}, {} waiting, {} joined",
                room.page,
                room.waiting_pads().len(),
                room.party.seats.len()
            );
        }
        let pixels = autoreleasepool(|_| paint(art, desk, Format::Film))?;
        out.write_all(&pixels).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Actual lobby and keyboard driven only by timed reports, with no native reader attached.
fn friends(
    desk: &mut Desk,
    art: &mut Artwork,
    out: &std::path::Path,
    film: bool,
) -> Result<(), String> {
    use hn_input::{
        DeviceId, DeviceStatus, Transport,
        finding::{Caller, Heard, Pair, Spot},
        pairing::Bluetooth,
    };
    use hn_menu::{Key, PadLabels};
    use hn_voice::{Played, State, Why};
    let mut stream = io::stdout().lock();
    desk.listen_with(Played::says(&["Ali", "Allie", "Aly"]));
    let mut pads = devices(3);
    let statuses: Vec<_> = pads
        .iter()
        .enumerate()
        .map(|(i, p)| DeviceStatus {
            id: DeviceId::made_up(i as u64 + 1),
            kind: p.kind(),
            name: p.name.clone(),
            player: Some(i),
            transport: Transport::Bluetooth,
            ..DeviceStatus::made_up()
        })
        .collect();
    let caller = Caller {
        spot: Spot::new(17),
        kind: Kind::SwitchPro,
        known: false,
    };
    for n in 0..if film { 382 } else { 385 } {
        let now = 1. + n as f64 / 30.;
        let count = if n < 93 { 2 } else { 3 };
        let connect = (35..93).contains(&n);
        let mut air = Heard::default();
        if connect {
            air.callers.push(caller.clone());
            if n > 35 {
                air.pair = Pair::Busy;
            }
        } else if n == 93 {
            air.pair = Pair::Made;
        }
        pads[0].pad.buttons = if (2..6).contains(&n) { B::SOUTH } else { 0 };
        pads[1].pad.buttons = if (8..12).contains(&n) { B::SOUTH } else { 0 };
        pads[2].pad.buttons = match n {
            130..135 | 242..247 | 331..335 | 344..348 => pads[2].confirm(),
            180..211 => B::START,
            213..217 | 222..226 | 231..235 => B::DOWN,
            260..265 => B::RIGHT_CLICK,
            351..379 => pads[2].cancel(),
            _ => 0,
        };
        if (110..125).contains(&n) {
            pads[2].pad.left_x = 15000;
        } else {
            pads[2].pad.left_x = 0;
        }
        desk.pads(&pads[..count], now);
        desk.air(air);
        desk.controllers(statuses[..count].to_vec(), Bluetooth::On);
        if n == 163 {
            desk.press(Zone::Seat(2));
        }
        if !film && n == 383 {
            desk.press(Zone::Seat(2));
            desk.press(Zone::InspectSettings);
            desk.press(Zone::Name);
            for _ in 0..3 {
                desk.press(Zone::Key(Key::Delete));
            }
            desk.listen_with(Played::still(State::Cannot(Why::Microphone)));
            desk.press(Zone::Key(Key::Microphone));
        }
        let room = desk.front.room();
        if room.is_starting() || room.in_game {
            return Err(format!("Unexpected Play at {n}"));
        }
        let shot = match n {
            71 => Some(("1 Connecting", Page::Lobby)),
            115 => Some(("2 Connected", Page::Lobby)),
            304 => Some(("4 Listening", Page::Keyboard)),
            328 => Some(("5 Choices", Page::Keyboard)),
            384 => Some(("6 Permission refused", Page::Keyboard)),
            _ => None,
        };
        if let Some((name, page)) = shot {
            eprintln!("{n} {name} {:?} {:?}", room.page, room.current());
            if room.page != page
                || n == 71 && !matches!(room.connecting.finder.active(),Some(s) if s==caller.spot)
                || n == 115 && room.waiting_pads().len() != 1
                || n == 304
                    && !room
                        .typing
                        .as_ref()
                        .is_some_and(|t| matches!(t.speech, State::Listening { .. }))
                || n == 328
                    && !room
                        .typing
                        .as_ref()
                        .is_some_and(|t| t.choices.len() == 3 && t.at == 3)
                || n == 384
                    && !room
                        .typing
                        .as_ref()
                        .is_some_and(|t| matches!(t.speech, State::Cannot(Why::Microphone)))
            {
                return Err(format!("Unexpected state at {n}"));
            }
            if !film {
                save(art, desk, out, name)?;
            }
        }
        if n == 380 && (room.called(2) != "Ali" || room.page != Page::Lobby) {
            return Err(format!("Name or return failed at {n}: {:?}", room.page));
        }
        if film {
            let bytes = autoreleasepool(|_| paint(art, desk, Format::Film))?;
            stream.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        desk.take_outcomes();
    }
    if !film {
        desk.press(Zone::Key(Key::Cancel));
        desk.press(Zone::Close);
        for n in 0..34 {
            if n == 0 {
                desk.front
                    .menu()
                    .unwrap()
                    .xbox_event(hn_menu::XboxStep::Connecting);
            }
            if n == 20 {
                desk.front
                    .menu()
                    .unwrap()
                    .xbox_event(hn_menu::XboxStep::Asking);
            }
            desk.pads(&pads, 14. + n as f64 / 30.);
            desk.air(Heard::default());
            desk.controllers(statuses.clone(), Bluetooth::On);
        }
        if desk.front.room().connecting.xbox_step() != Some(hn_menu::XboxStep::Asking) {
            return Err("No Xbox confirmation".into());
        }
        save(art, desk, out, "8 Click on the Mac")?;
        desk.front
            .menu()
            .unwrap()
            .xbox_event(hn_menu::XboxStep::Failed);
        desk.pads(&pads, 15.3);
        desk.controllers(statuses.clone(), Bluetooth::On);
        desk.pads(&pads, 15.5);
        save(art, desk, out, "3 Did not connect")?;
    }
    Ok(())
}

fn menus(desk: &mut Desk, art: &mut Artwork, out: &std::path::Path) -> Result<(), String> {
    use hn_input::{DeviceId, DeviceStatus, pairing::Bluetooth};
    use hn_menu::XboxStep;
    let mut clock = 0.;
    let mut advance = |desk: &mut Desk, pads: &[Device], frames: usize| {
        for _ in 0..frames {
            clock += 1. / 60.;
            desk.pads(pads, clock);
            let there = pads
                .iter()
                .map(|p| DeviceStatus {
                    id: DeviceId::made_up(p.place as u64 + 1),
                    kind: p.kind(),
                    name: p.name.clone(),
                    player: Some(p.place),
                    ..DeviceStatus::made_up()
                })
                .collect();
            desk.controllers(there, Bluetooth::On);
        }
    };
    let mut shot = |desk: &Desk, name: &str| {
        eprintln!(
            "{name} {:?} {:?}",
            desk.front.room().page,
            desk.front.room().current()
        );
        save(art, desk, out, name)
    };
    let mut pads = devices(4);
    advance(desk, &[], 20);
    shot(desk, "01 Nobody")?;
    for n in 1..=4 {
        advance(desk, &pads[..n], 38);
        if n == 2 {
            shot(desk, "05 Waiting to join")?;
        }
        pads[n - 1].pad.buttons = B::START;
        advance(desk, &pads[..n], 4);
        pads[n - 1].pad.buttons = 0;
        advance(desk, &pads[..n], 64);
        let r = desk.front.room();
        if r.party.seats.len() != n || r.is_starting() || r.in_game {
            return Err("A join must only join".into());
        }
        if n == 1 {
            shot(desk, "02 One player")?;
        }
        if n == 2 {
            shot(desk, "03 Two players")?;
            let two = &pads[..2];
            desk.press(Zone::More);
            shot(desk, "07 Match setup")?;
            desk.press(Zone::Close);
            desk.press(Zone::Seat(0));
            advance(desk, two, 32);
            shot(desk, "08 Controls")?;
            desk.press(Zone::InspectSettings);
            shot(desk, "09 Edit controls")?;
            desk.press(Zone::Name);
            shot(desk, "15 Name")?;
            desk.press(Zone::Key(hn_menu::Key::Cancel));
            desk.press(Zone::Close);
            desk.press(Zone::Settings);
            shot(desk, "16 Settings")?;
            desk.press(Zone::Close);
            desk.press(Zone::Connect);
            shot(desk, "11 Connect")?;
            desk.press(Zone::Method(1));
            shot(desk, "12 Xbox")?;
            for (state, name) in [
                (XboxStep::Connecting, "13 Connecting"),
                (XboxStep::Failed, "14 Failed"),
            ] {
                desk.front.menu().unwrap().xbox_event(state);
                advance(desk, two, 32);
                shot(desk, name)?;
            }
            desk.press(Zone::Close);
            desk.press(Zone::Close);
            let room = desk.front.menu().unwrap();
            room.seat = 1;
            room.in_game = true;
            room.show_menu = true;
            room.open(Page::Match);
            shot(desk, "17 Pause")?;
            desk.front.menu().unwrap().open(Page::Controls);
            shot(desk, "10 Match controls")?;
            let room = desk.front.menu().unwrap();
            room.in_game = false;
            room.show_menu = false;
            room.open(Page::Lobby);
        }
    }
    pads[1].pad.buttons = B::WEST;
    pads[2].pad.left_trigger = 193;
    advance(desk, &pads, 6);
    shot(desk, "04 Four players")?;
    advance(desk, &pads[..3], 64);
    shot(desk, "06 Disconnected")
}
