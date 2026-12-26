//! Off-screen painting on the main thread, into bitmaps in memory. No window, no `NSApplication`, no event loop, no
//! controller, no focus. `HN_MENU_PAGES` names a folder for a picture of every page.
mod common;
use common::{SCREEN, Scratch, data, halo};
use hn_menu::ui::{Artwork, Board, View};
use hn_menu::*;
use objc2::{
    AnyThread, MainThreadMarker,
    rc::{Retained, autoreleasepool},
};
use objc2_app_kit::*;
use objc2_core_graphics::CGContext;
use objc2_foundation::NSDictionary;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

const W: isize = 1536;
const H: isize = 900;

fn art() -> Artwork {
    Artwork::new(&halo().join("work/build")).unwrap()
}
fn blank() -> Retained<NSBitmapImageRep> {
    // SAFETY: null asks AppKit for a packed 8-bit bitmap of its own.
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), W, H, 8, 4, true, false,
            NSDeviceRGBColorSpace, NSBitmapFormat::empty(), 0, 0)
    }
    .expect("a bitmap")
}
fn paint(desk: &Desk, art: &mut Artwork) -> (Board, Retained<NSBitmapImageRep>) {
    let bitmap = blank();
    let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
        .unwrap()
        .CGContext();
    let previous = NSGraphicsContext::currentContext();
    let flipped = NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true);
    NSGraphicsContext::setCurrentContext(Some(&flipped));
    CGContext::translate_ctm(Some(&cg), 0., H as f64);
    CGContext::scale_ctm(Some(&cg), 1., -1.);
    let board = desk.draw(art, W as f64, H as f64);
    CGContext::flush(Some(&cg));
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    for hit in &board.hits {
        let b = hit.bounds;
        assert!(!hit.label.is_empty(), "unlabelled {:?}", hit.zone);
        assert!(
            b.x >= 0. && b.y >= 0. && b.max_x() <= W as f64 && b.max_y() <= H as f64,
            "off the screen: {hit:?}"
        );
        assert!(b.width > 0. && b.height > 0.);
    }
    // The rules of a page that is read from a couch. They hold for every page these tests ever paint.
    let room = desk.front.room();
    let page = room.page;
    let mut wrong = vec![];
    if board.smallest < 22. {
        wrong.push(format!("{page:?}: writing of {} points", board.smallest))
    }
    for words in &board.cut {
        wrong.push(format!("{page:?} cuts off {words:?}"))
    }
    if desk.ready() && board.gold != room.current() {
        let (gold, does) = (board.gold, room.current());
        wrong.push(format!("{page:?}: {gold:?} is gold, but A does {does:?}"))
    }
    WRONG.with_borrow_mut(|all| all.extend(wrong));
    (board, bitmap)
}
thread_local! {
    /// What was wrong with the pages painted so far. The end of `main` looks at it, so that one run shows all of it.
    static WRONG: RefCell<BTreeSet<String>> = RefCell::default();
}
/// Paints, and keeps the picture where `HN_MENU_PAGES` says.
fn shoot(desk: &Desk, art: &mut Artwork, name: &str) -> Board {
    let (board, bitmap) = paint(desk, art);
    assert!(colours(&bitmap) > 50, "{name} is empty");
    if let Some(folder) = std::env::var_os("HN_MENU_PAGES") {
        save(
            &bitmap,
            &std::path::Path::new(&folder).join(format!("{name}.png")),
        );
    }
    board
}
/// How many different colours: a page that did not paint has one.
fn colours(bitmap: &NSBitmapImageRep) -> usize {
    let length = (bitmap.pixelsHigh() * bitmap.bytesPerRow()) as usize;
    // SAFETY: the bitmap's only plane, alive and no longer drawn into.
    let bytes = unsafe { std::slice::from_raw_parts(bitmap.bitmapData(), length) };
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .step_by(7)
        .collect::<HashSet<_>>()
        .len()
}
fn save(bitmap: &NSBitmapImageRep, file: &std::path::Path) {
    // SAFETY: no properties asks for AppKit's usual PNG.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    std::fs::write(file, png.unwrap().to_vec()).unwrap();
}
fn has(board: &Board, zone: Zone) -> bool {
    board.hits.iter().any(|h| h.zone == zone)
}
fn says(board: &Board, words: &str) -> bool {
    board.reading.iter().any(|(_, t)| t.contains(words))
}

/// Not the first start: the page about macOS's questions was read.
fn desk(scratch: &Scratch) -> Desk {
    let places = scratch.places();
    let plan = MatchPlan::from_memory(data(), places.recall().0, places.creations());
    places.remember(&plan, true).unwrap();
    Desk::new(data(), places, SCREEN, 0.)
}
fn ready(desk: &mut Desk) {
    desk.line(&Report::WarmUp.to_line(), 0.).unwrap();
    desk.line(&Report::Ready.to_line(), 0.).unwrap();
}
fn pads(n: usize, buttons: u16) -> Vec<Device> {
    (0..n)
        .map(|place| {
            let mut d = Device {
                place,
                name: "Xbox Wireless Controller".into(),
                twin: place,
                ..Default::default()
            };
            d.pad.buttons = buttons;
            d
        })
        .collect()
}
/// Presses `button` on the first controller and lets go. Returns the time after.
fn tap(desk: &mut Desk, n: usize, button: u16, now: f64) -> f64 {
    let mut down = pads(n, 0);
    down[0].pad.buttons = button;
    desk.pads(&down, now + 0.3);
    desk.pads(&pads(n, 0), now + 0.35);
    now + 0.4
}
/// `n` players have joined and settled.
fn join(desk: &mut Desk, n: usize) -> f64 {
    desk.pads(&pads(n, 0), 0.1);
    desk.pads(&pads(n, Control::SOUTH), 0.2);
    desk.pads(&pads(n, 0), 0.3);
    desk.pads(&pads(n, 0), 2.);
    2.
}
fn request(desk: &mut Desk) -> LaunchRequest {
    let mut outcomes = desk.take_outcomes();
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    let Outcome::Launch(request) = outcomes.remove(0) else {
        panic!("not a launch");
    };
    request.check().unwrap();
    assert_eq!(
        LaunchRequest::from_json(&request.to_json().unwrap()).unwrap(),
        *request
    );
    *request
}

fn preparing_view_follows_the_report_lines() {
    let scratch = Scratch::new("paint-prepare");
    let (mut desk, mut art) = (desk(&scratch), art());
    let (board, bitmap) = paint(&desk, &mut art);
    assert!(says(&board, "Checking the graphics") && board.hits.is_empty());
    assert!(colours(&bitmap) > 50);
    // An ordinary start passes here too: it must not talk of a first launch or an update.
    assert!(!says(&board, "macOS") && !says(&board, "first launch"));
    // No menu, and no launch, before everything is prepared.
    desk.pads(&pads(2, Control::SOUTH), 0.5);
    desk.key(36, false, "\r");
    desk.press(Zone::Play);
    assert!(desk.take_outcomes().is_empty());
    assert!(desk.line("nonsense", 1.).is_err());
    assert!(desk.line(&Report::Ready.to_line(), 1.).is_err());
    let rebuild = Report::Rebuild {
        why: Why::MacOsUpdated,
        total: 200,
    };
    desk.line(&rebuild.to_line(), 1.).unwrap();
    desk.line(&Report::Built(100).to_line(), 11.).unwrap();
    let (board, half) = paint(&desk, &mut art);
    assert!(says(&board, "macOS was updated") && says(&board, "50%"));
    desk.line(&Report::Built(200).to_line(), 20.).unwrap();
    let (_, full) = paint(&desk, &mut art);
    assert!(
        half.TIFFRepresentation() != full.TIFFRepresentation(),
        "the bar did not move"
    );
    desk.line(&Report::Failed("disk full".into()).to_line(), 21.)
        .unwrap();
    let (board, _) = paint(&desk, &mut art);
    assert!(says(&board, "disk full") && has(&board, Zone::TryAgain) && has(&board, Zone::Quit));
    shoot(&desk, &mut art, "preparing-failed");
    desk.key(36, false, "\r");
    assert_eq!(desk.take_outcomes(), [Outcome::TryAgain]);
    // The same with a controller, though nobody has joined yet. What is held down from before does not count.
    let fail = |desk: &mut Desk, now| {
        desk.line(&Report::Failed("disk full".into()).to_line(), now)
            .unwrap()
    };
    desk.pads(&pads(1, Control::SOUTH), 22.);
    fail(&mut desk, 23.);
    desk.pads(&pads(1, Control::SOUTH), 24.);
    assert!(desk.take_outcomes().is_empty());
    for (button, now) in [(Control::SOUTH, 25.), (Control::START, 27.)] {
        desk.pads(&pads(1, 0), now);
        desk.pads(&pads(1, button), now + 1.);
        assert_eq!(desk.take_outcomes(), [Outcome::TryAgain]);
        fail(&mut desk, now + 1.5);
    }
    desk.pads(&pads(1, 0), 30.);
    desk.pads(&pads(1, Control::EAST), 31.);
    desk.pads(&pads(1, Control::EAST), 31.4);
    assert!((desk.quit_fraction() - 0.5).abs() < 0.01 && desk.take_outcomes().is_empty());
    desk.pads(&pads(1, Control::EAST), 32.);
    assert_eq!(desk.take_outcomes(), [Outcome::Quit]);
    desk.press(Zone::TryAgain);
    desk.take_outcomes();
    desk.line(&Report::WarmUp.to_line(), 0.).unwrap();
    let (board, _) = paint(&desk, &mut art);
    assert!(says(&board, "Warming up") && !says(&board, "macOS"));
    desk.line(&Report::Ready.to_line(), 0.).unwrap();
    let (board, _) = paint(&desk, &mut art);
    assert!(has(&board, Zone::Play) && !says(&board, "Warming up"));
}

fn all_seven_games_are_picked_and_handed_over() {
    let scratch = Scratch::new("paint-games");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    let now = join(&mut desk, 2);
    let (board, _) = paint(&desk, &mut art);
    for i in 0..ENGINES.len() {
        assert!(has(&board, Zone::Game(i)), "game {i} has no tile");
    }
    for i in 0..4 {
        assert!(has(&board, Zone::Seat(i)));
    }
    let mut picked = HashSet::new();
    for i in 0..ENGINES.len() {
        desk.press(Zone::Game(i));
        let (board, bitmap) = paint(&desk, &mut art);
        assert!(colours(&bitmap) > 1000, "game {i} is not painted");
        for zone in desk.front.menu().unwrap().main_nav() {
            assert!(has(&board, zone), "{zone:?} of game {i}");
        }
        // Every choice is on the lobby or one press behind it.
        let fields = desk.front.menu().unwrap().plan.fields();
        desk.press(Zone::More);
        let more = shoot(&desk, &mut art, &format!("more-{i}"));
        for field in fields {
            let zone = Zone::Field(field);
            assert!(has(&board, zone) || has(&more, zone), "{field} of game {i}");
        }
        desk.key(53, false, "");
        desk.pads(&pads(2, 0), now + i as f64 * 2.);
        desk.press(Zone::Play);
        picked.insert(request(&mut desk).game);
    }
    assert_eq!(picked, ENGINES.iter().map(|g| g.to_string()).collect());
}

fn one_to_four_players_start_with_a_controller() {
    for n in 1..=4 {
        let scratch = Scratch::new("paint-players");
        let mut desk = desk(&scratch);
        ready(&mut desk);
        let now = join(&mut desk, n);
        desk.pads(&pads(n, 0), now + 1.);
        tap(&mut desk, n, Control::START, now + 1.);
        assert_eq!(request(&mut desk).players.len(), n);
        // Kept for the next start.
        assert!(scratch.places().recall().0.selection.is_some());
    }
}

fn choose_mode(desk: &mut Desk, id: &str) {
    let room = desk.front.menu().unwrap();
    let mode = room.plan.game().modes.iter().position(|m| m.id == id);
    room.plan.change_mode(mode.unwrap());
}

fn every_page_paints_and_keys_move_between_them() {
    let scratch = Scratch::new("paint-pages");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    let now = join(&mut desk, 3);
    let check = |desk: &mut Desk, art: &mut Artwork, name: &str, page: ScreenPage, zone: Zone| {
        assert_eq!(desk.front.menu().unwrap().page, page);
        let board = shoot(desk, art, name);
        assert!(has(&board, zone), "{page:?}: no {zone:?}");
        // Whatever can be selected is somewhere on the page, and gold there.
        for i in 0..desk.front.menu().unwrap().actions().len().min(60) {
            let mut other = desk.front.room().clone();
            other.cursor = i;
            std::mem::swap(desk.front.menu().unwrap(), &mut other);
            paint(desk, art);
            std::mem::swap(desk.front.menu().unwrap(), &mut other);
        }
    };
    use ScreenPage as Page;
    desk.key(1, false, "s");
    let last = Setting::ALL.len() - 1;
    check(
        &mut desk,
        &mut art,
        "settings",
        Page::Settings,
        Zone::Row(last),
    );
    desk.key(53, false, "");
    desk.key(8, false, "c");
    check(
        &mut desk,
        &mut art,
        "controls",
        Page::Controls,
        Zone::Row(7),
    );
    desk.key(48, false, "\t");
    // It opened for player 3, who used a controller last.
    assert_eq!(desk.front.menu().unwrap().seat, 3);
    desk.key(53, false, "");
    desk.key(4, false, "h");
    check(&mut desk, &mut art, "guide", Page::Guide, Zone::Close);
    desk.key(53, false, "");
    // Every kind of controller has its steps.
    let methods = hn_input::pairing::Method::ALL.len();
    desk.key(35, false, "p");
    check(
        &mut desk,
        &mut art,
        "connect",
        Page::Connect,
        Zone::Method(methods - 1),
    );
    for i in 0..methods {
        desk.press(Zone::Method(i));
        let name = format!("connect-{i}");
        check(&mut desk, &mut art, &name, Page::Connect, Zone::Method(i));
    }
    desk.key(53, false, "");
    desk.key(53, false, "");
    assert!(matches!(
        desk.take_outcomes()[..],
        [Outcome::Controllers(_), ..]
    ));
    let map = Page::Chooser(MatchField::Map);
    desk.press(Zone::Field(MatchField::Map));
    check(&mut desk, &mut art, "maps", map, Zone::Choice(0));
    for shelf in desk.front.menu().unwrap().shelves() {
        desk.press(Zone::Shelf(shelf));
        let name = format!("maps-{}", shelf.name());
        check(&mut desk, &mut art, &name, map, Zone::Shelf(shelf));
    }
    desk.key(53, false, "");
    for field in [MatchField::Mode, MatchField::Rule, MatchField::Layout] {
        desk.press(Zone::Field(field));
        let name = format!("choose-{field}");
        check(
            &mut desk,
            &mut art,
            &name,
            Page::Chooser(field),
            Zone::Choice(0),
        );
        desk.key(53, false, "");
    }
    desk.press(Zone::Diagram);
    check(&mut desk, &mut art, "map", Page::Map, Zone::Diagram);
    desk.press(Zone::Diagram);
    check(&mut desk, &mut art, "map-diagram", Page::Map, Zone::Diagram);
    desk.key(53, false, "");
    // Campaign, its skulls, and a film.
    choose_mode(&mut desk, "campaign");
    desk.press(Zone::More);
    let board = shoot(&desk, &mut art, "more-campaign");
    assert!(has(&board, Zone::Field(MatchField::Difficulty)));
    desk.press(Zone::Field(MatchField::Difficulty));
    check(
        &mut desk,
        &mut art,
        "choose-difficulty",
        Page::Chooser(MatchField::Difficulty),
        Zone::Choice(3),
    );
    desk.key(53, false, "");
    desk.press(Zone::Field(MatchField::Skulls));
    desk.press(Zone::Choice(0));
    check(
        &mut desk,
        &mut art,
        "skulls",
        Page::Chooser(MatchField::Skulls),
        Zone::Choice(0),
    );
    assert!(desk.front.menu().unwrap().plan.skull_is_on(0));
    tap(&mut desk, 3, Control::START, now);
    assert_eq!(desk.front.menu().unwrap().page, Page::More);
    desk.key(53, false, "");
    let room = desk.front.menu().unwrap();
    assert_eq!(room.page, Page::Lobby);
    room.films = vec![Film {
        game: room.plan.game().id.clone(),
        name: "Film · test".into(),
        file: scratch.0.join("private/test.film"),
    }];
    let (board, _) = paint(&desk, &mut art);
    assert!(has(&board, Zone::Films));
    desk.press(Zone::Films);
    check(&mut desk, &mut art, "films", Page::Films, Zone::Film(0));
    // The film is not there, so nothing is handed over and the menu says why.
    desk.press(Zone::Film(0));
    assert!(desk.take_outcomes().is_empty());
    assert!(!desk.front.menu().unwrap().notice.is_empty());
    desk.key(53, false, "");
    desk.press(Zone::Opponents);
    check(
        &mut desk,
        &mut art,
        "opponents",
        Page::Opponents,
        Zone::Opponent(8),
    );
    desk.key(53, false, "");
    desk.press(Zone::ChangePlaces);
    check(
        &mut desk,
        &mut art,
        "change-places",
        Page::ChangePlaces,
        Zone::Close,
    );
    desk.take_outcomes();
}

fn the_pages_of_a_match_paint() {
    let scratch = Scratch::new("paint-match");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    join(&mut desk, 3);
    choose_mode(&mut desk, "forge");
    let room = desk.front.menu().unwrap();
    room.in_game = true;
    room.show_menu = true;
    room.open(ScreenPage::Match);
    let lines = room.menu_items().len();
    room.flash("Map saved.", 5.);
    let board = shoot(&desk, &mut art, "pause-forge");
    assert!(has(&board, Zone::SaveMap) && has(&board, Zone::Louder(1)));
    let notice = board
        .reading
        .iter()
        .find(|(_, t)| t == "Map saved.")
        .map(|(rect, _)| *rect)
        .unwrap();
    let lowest = board
        .hits
        .iter()
        .map(|h| h.bounds.max_y())
        .fold(0.0f64, f64::max);
    assert!(
        lowest <= notice.y,
        "Forge pause bottom row ({lowest}) overlaps notice ({})",
        notice.y
    );
    desk.front.menu().unwrap().notice_until = 0.;
    for i in 0..lines {
        desk.front.menu().unwrap().cursor = i;
        paint(&desk, &mut art);
    }
    // The volume moves with left and right, and the number on the page with it.
    desk.front.menu().unwrap().cursor = 1;
    let volume = |board: &Board| {
        let row = board.hits.iter().find(|h| h.zone == Zone::Volume);
        row.unwrap().label.clone()
    };
    assert_eq!(volume(&paint(&desk, &mut art).0), "Volume  75%");
    desk.key(124, false, "");
    let board = shoot(&desk, &mut art, "pause-volume");
    assert_eq!(volume(&board), "Volume  80%");
    // Another app came to the front.
    desk.front.menu().unwrap().away = true;
    let board = shoot(&desk, &mut art, "pause-away");
    assert!(says(&board, "ANOTHER APP IS IN FRONT"));
    desk.front.menu().unwrap().away = false;
    for (page, name) in [
        (ScreenPage::Controls, "pause-controls"),
        (ScreenPage::Guide, "pause-guide"),
    ] {
        desk.front.menu().unwrap().open(page);
        shoot(&desk, &mut art, name);
        desk.front.menu().unwrap().away = true;
        let away_board = paint(&desk, &mut art).0;
        assert!(
            says(&away_board, "ANOTHER APP IS IN FRONT"),
            "{name} missing away banner"
        );
        desk.front.menu().unwrap().away = false;
    }
    desk.front.menu().unwrap().open(ScreenPage::Match);
    // What to hold is named by a word on a controller whose letters are not known. It stays inside its line: beside the
    // line, the page looks as it does beside a line without it.
    let unknown = |buttons| {
        let mut all = pads(3, buttons);
        all.iter_mut().for_each(|d| d.name = "USB Gamepad".into());
        all
    };
    desk.pads(&unknown(0), 8.);
    let room = desk.front.menu().unwrap();
    (room.cursor, room.keys) = (0, false);
    room.last_input_pad = Some(unknown(0).remove(0));
    shoot(&desk, &mut art, "pause-unknown-controller");
    let (board, bitmap) = paint(&desk, &mut art);
    let beside = |name: &str| {
        let row = board.hits.iter().find(|h| h.label.trim() == name).unwrap();
        let (x, y) = (row.bounds.max_x() as usize + 2, row.bounds.y as usize);
        let line = bitmap.bytesPerRow() as usize;
        // SAFETY: the bitmap's only plane, alive and no longer drawn into; the line is inside the picture.
        let at = |y: usize| unsafe {
            std::slice::from_raw_parts(bitmap.bitmapData().add(y * line + 4 * x), 4 * 24)
        };
        (0..row.bounds.height as usize)
            .flat_map(|n| at(y + n).to_vec())
            .collect::<Vec<u8>>()
    };
    for held in ["Restart match", "Return to lobby"] {
        assert!(beside(held) == beside("How to play"), "{held} sticks out");
    }
    // Somebody's controller is off.
    desk.pads(&pads(2, 0), 9.);
    let board = shoot(&desk, &mut art, "pause-missing");
    assert!(says(&board, "PLAYER 3"));
    // Loading, and holding "back" to stop it.
    let room = desk.front.menu().unwrap();
    (room.show_menu, room.busy_text) = (false, "Loading…".into());
    let board = shoot(&desk, &mut art, "loading");
    assert!(board.hits.is_empty());
    desk.pads(&pads(2, Control::EAST), 10.);
    desk.pads(&pads(2, Control::EAST), 10.4);
    shoot(&desk, &mut art, "loading-cancel");
    desk.pads(&unknown(0), 11.);
    desk.front.menu().unwrap().keys = false;
    shoot(&desk, &mut art, "loading-unknown-controller");
}

fn the_lobby_paints_in_every_state() {
    let scratch = Scratch::new("paint-lobby");
    let places = scratch.places();
    // The very first start.
    let mut art = art();
    let mut first = Desk::new(data(), places.clone(), SCREEN, 0.);
    ready(&mut first);
    let board = shoot(&first, &mut art, "setup");
    assert!(has(&board, Zone::SetUp));
    first.press(Zone::SetUp);
    assert!(places.recall().0.set_up);
    let board = shoot(&first, &mut art, "lobby-empty");
    assert!(has(&board, Zone::Play) && says(&board, "Plug in a controller"));

    // One to four players, with a battery that is low and one controller gone, and a mission to go on with.
    let mut p = MatchPlan::from_memory(data(), places.recall().0, places.creations());
    common::mode(&mut p, "campaign");
    let request = common::launch(&p, 4, &places).unwrap();
    let progress = Progress::of(&request).unwrap();
    places.note(&progress).unwrap();
    std::fs::write(places.saved_game(&progress.name()), "x").unwrap();
    for n in 1..=4 {
        let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
        ready(&mut desk);
        join(&mut desk, n);
        let mut there = pads(n, 0);
        for (d, percent) in there.iter_mut().zip([82, 64, 9, 41]) {
            d.battery = Some(Charge {
                percent,
                charging: percent == 41,
            });
        }
        if n == 4 {
            there[1].name = "DualSense Wireless Controller".into();
            there[3].name = "Pro Controller".into();
            there[3].kind = Some(hn_input::Kind::Switch2Pro);
        }
        desk.pads(&there, 3.);
        desk.pads(&there, 20.);
        let board = shoot(&desk, &mut art, &format!("lobby-{n}"));
        assert!(has(&board, Zone::Continue));
        let card = board.hits.iter().find(|h| h.zone == Zone::Seat(0));
        assert!(card.unwrap().label.contains("battery 82%"));
        assert_eq!(has(&board, Zone::Opponents), n == 1);
        assert_eq!(says(&board, "Player 3’s controller is low"), n >= 3, "{n}");
        // Every place the cursor can go is gold there.
        for zone in desk.front.menu().unwrap().main_nav() {
            desk.front.menu().unwrap().focus = zone;
            paint(&desk, &mut art);
        }
        desk.front.menu().unwrap().focus = Zone::Play;
        if n == 4 {
            // The picker and the match menu as four players with controllers see them.
            let room = desk.front.menu().unwrap();
            for map in [1, 6, 4, 9] {
                room.plan.turn_favourite(map);
            }
            desk.press(Zone::Field(MatchField::Map));
            shoot(&desk, &mut art, "maps-4");
            desk.key(53, false, "");
            let mut playing = Desk::new(data(), places.clone(), SCREEN, 0.);
            ready(&mut playing);
            join(&mut playing, 4);
            choose_mode(&mut playing, "campaign");
            let room = playing.front.menu().unwrap();
            (room.in_game, room.show_menu) = (true, true);
            room.open(ScreenPage::Match);
            shoot(&playing, &mut art, "pause-4");
        }
        let gone = there.split_off(1);
        desk.pads(&gone, 21.);
        shoot(&desk, &mut art, &format!("lobby-{n}-gone"));
    }
}

/// The names come from the collection, so all of them are tried where the room is smallest.
fn every_name_fits() {
    let scratch = Scratch::new("paint-names");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    join(&mut desk, 1);
    let games = data();
    for (game, title) in games.games.iter().enumerate() {
        for mode in 0..title.modes.len() {
            let room = desk.front.menu().unwrap();
            room.plan.change_title(game);
            room.plan.change_mode(mode);
            for page in [ScreenPage::Lobby, ScreenPage::More] {
                desk.front.menu().unwrap().open(page);
                paint(&desk, &mut art);
            }
            desk.front.menu().unwrap().open(ScreenPage::Lobby);
            // Alone, with a mission to go on with: the most buttons there can be.
            let versus = title.modes.iter().position(|m| m.mode == 3);
            if title.modes[mode].mode != 1 {
                continue;
            }
            for level in &title.modes[mode].maps {
                let room = desk.front.menu().unwrap();
                room.plan.change_mode(versus.unwrap_or(mode));
                room.progress = vec![Progress {
                    game: title.id.clone(),
                    map: level.id,
                    insertion: 0,
                    mission: -1,
                    players: 1,
                    difficulty: 3,
                    skulls: 0,
                    finished: false,
                }];
                assert!(has(&paint(&desk, &mut art).0, Zone::Continue));
            }
        }
        // The picker, page by page.
        let room = desk.front.menu().unwrap();
        room.progress.clear();
        room.plan.change_mode(0);
        room.plan.expanded(true);
        let field = room.plan.map_field();
        room.open(ScreenPage::Chooser(field));
        for at in (0..room.actions().len()).step_by(12) {
            desk.front.menu().unwrap().cursor = at;
            paint(&desk, &mut art);
        }
        desk.front.menu().unwrap().open(ScreenPage::Lobby);
    }
}

fn the_view_paints_without_a_window() {
    let mtm = MainThreadMarker::new().expect("the main thread");
    let scratch = Scratch::new("paint-view");
    let mut desk = desk(&scratch);
    ready(&mut desk);
    join(&mut desk, 2);
    let desk = Rc::new(RefCell::new(desk));
    let view = View::new(desk.clone(), art(), mtm);
    assert!(view.window().is_none());
    let bounds = view.bounds();
    let shot = view.bitmapImageRepForCachingDisplayInRect(bounds).unwrap();
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &shot);
    let board = view.board();
    assert!(has(&board, Zone::Play) && colours(&shot) > 1000);
    assert!(board.hit(-1., -1.).is_none());
    // A screen reader hears the text and the buttons.
    let children: Option<Retained<objc2_foundation::NSArray>> =
        // SAFETY: the view's own method.
        unsafe { objc2::msg_send![&*view, accessibilityChildren] };
    assert_eq!(
        children.unwrap().count(),
        board.hits.len() + board.reading.len()
    );
    view.deliver();
    assert!(desk.borrow_mut().take_outcomes().is_empty());
}

fn main() {
    let tests: [(&str, fn()); 8] = [
        ("every_name_fits", every_name_fits),
        (
            "preparing_view_follows_the_report_lines",
            preparing_view_follows_the_report_lines,
        ),
        (
            "all_seven_games_are_picked_and_handed_over",
            all_seven_games_are_picked_and_handed_over,
        ),
        (
            "one_to_four_players_start_with_a_controller",
            one_to_four_players_start_with_a_controller,
        ),
        (
            "every_page_paints_and_keys_move_between_them",
            every_page_paints_and_keys_move_between_them,
        ),
        ("the_pages_of_a_match_paint", the_pages_of_a_match_paint),
        (
            "the_lobby_paints_in_every_state",
            the_lobby_paints_in_every_state,
        ),
        (
            "the_view_paints_without_a_window",
            the_view_paints_without_a_window,
        ),
    ];
    for (name, test) in tests {
        autoreleasepool(|_| test());
        println!("test {name} ... ok");
    }
    let wrong = WRONG.take();
    assert!(wrong.is_empty(), "{wrong:#?}");
    println!("\ntest result: ok. {} passed; 0 failed", tests.len());
}
