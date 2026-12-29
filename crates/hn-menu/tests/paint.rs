//! Off-screen painting on the main thread, into bitmaps in memory. No window, no `NSApplication`, no event loop, no
//! controller, no focus. `HN_MENU_PAGES` names a folder for a picture of every page.
mod common;
use common::{SCREEN, Scratch, data, halo, mode, title};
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
    // Nothing comes from the helper: macOS may be asking about the games' folder. Its first word ends that.
    let asks = "Your Mac may be asking a question. Answer it with the mouse or keyboard.";
    for (read, now, seen) in [(false, 4.9, false), (false, 5., true), (true, 60., false)] {
        let scratch = Scratch::new("paint-asking");
        let mut desk = self::desk(&scratch);
        desk.pads(&[], now);
        if read {
            desk.line(&Report::Read.to_line(), now).unwrap();
        }
        let board = shoot(&desk, &mut art, &format!("preparing-asking-{seen}"));
        assert_eq!(says(&board, asks), seen, "{now}");
        assert!(says(&board, "Checking the graphics"));
        desk.line(&Report::Failed(NOT_ALLOWED.into()).to_line(), now)
            .unwrap();
        let board = shoot(&desk, &mut art, "preparing-refused");
        assert!(says(
            &board,
            "Files & Folders, then close Halo and open it again."
        ));
        assert!(has(&board, Zone::Quit) && !has(&board, Zone::TryAgain));
        for wrong in ["missing", "Your saves are safe", "ry again"] {
            assert!(!says(&board, wrong), "{wrong}");
        }
    }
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
    // A film has its own map and rules. The page must not name those that are chosen for the next match.
    let room = desk.front.menu().unwrap();
    let chosen = [
        room.plan.level().name.clone(),
        room.plan.mode().name.clone(),
    ];
    let names_them = |board: &Board| chosen.iter().any(|name| says(board, name));
    assert!(names_them(&paint(&desk, &mut art).0));
    desk.front.menu().unwrap().film = true;
    assert!(!names_them(&shoot(&desk, &mut art, "loading-film")));
    let room = desk.front.menu().unwrap();
    (room.show_menu, room.busy_text) = (true, String::new());
    room.open(ScreenPage::Match);
    assert!(!names_them(&shoot(&desk, &mut art, "pause-film")));
}

/// A message lies over nothing that can be chosen, and so not over the line it is about.
fn a_message_covers_no_line() {
    let scratch = Scratch::new("paint-message");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    join(&mut desk, 2);
    for page in [
        ScreenPage::Settings,
        ScreenPage::Controls,
        ScreenPage::Guide,
        ScreenPage::Connect,
        ScreenPage::More,
        ScreenPage::Opponents,
        ScreenPage::Map,
        ScreenPage::ChangePlaces,
        ScreenPage::Films,
        ScreenPage::Chooser(MatchField::Mode),
        ScreenPage::Chooser(MatchField::Rule),
        ScreenPage::Chooser(MatchField::Map),
    ] {
        let room = desk.front.menu().unwrap();
        room.open(page);
        room.flash("Keep the button down to do that.", 5.);
        let board = shoot(&desk, &mut art, &format!("message-{page:?}"));
        let said = board
            .reading
            .iter()
            .find(|(_, t)| t.starts_with("Keep the"));
        let bar = said.unwrap().0;
        for hit in &board.hits {
            let b = hit.bounds;
            let apart = b.max_x() <= bar.x
                || bar.max_x() <= b.x
                || b.max_y() <= bar.y
                || bar.max_y() <= b.y;
            assert!(apart, "{page:?}: the message covers {:?}", hit.label);
        }
    }
}

/// The longest messages, on the one line that the lobby has for them, and over the page that they come up on.
fn the_long_messages_fit() {
    let scratch = Scratch::new("paint-words");
    let (mut desk, mut art) = (desk(&scratch), art());
    let full = "Not enough space on your Mac. Halo needs 118 GB free, and you have 104 GB.";
    desk.line(&Report::Failed(full.into()).to_line(), 0.)
        .unwrap();
    shoot(&desk, &mut art, "words-full");
    desk.press(Zone::TryAgain);
    ready(&mut desk);
    join(&mut desk, 1);
    for (i, words) in [
        "The settings were not saved. Another part of Halo was saving just then. Your next change will save this too.",
        "The last match wouldn’t close, so Halo stopped it. What was saved before is still there.",
        "Your Mac is asking about Bluetooth. Click Allow or Don’t Allow, then press Play again.",
        "Unavailable right now (files missing or changed): Halo: Combat Evolved, Halo 2, Halo 3, Halo 3: ODST.",
        "It is connected. Press the bottom button on it to join.",
        "Press A or × on your controller to join first.",
        "Player 1’s controller is gone. Turn it on, or press A or × on another one.",
    ]
    .into_iter()
    .enumerate()
    {
        for page in [ScreenPage::Lobby, ScreenPage::Known] {
            let room = desk.front.menu().unwrap();
            room.open(page);
            room.flash(words, 9.);
            let board = shoot(&desk, &mut art, &format!("words-{i}-{page:?}"));
            assert!(says(&board, words));
        }
    }
    let room = desk.front.menu().unwrap();
    room.open(ScreenPage::Lobby);
    (room.in_game, room.show_menu, room.busy_text) = (true, false, "Loading…".into());
    desk.question_over_loading(true);
    assert!(desk.front.room().busy_text.contains("mouse or keyboard"));
    shoot(&desk, &mut art, "words-question");
}

/// Whoever presses while player 1's controller is gone becomes player 1, so only that place asks for a press.
fn only_the_lost_players_place_asks_for_a_press() {
    let scratch = Scratch::new("paint-lost");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    join(&mut desk, 2);
    let mut there = pads(3, 0);
    let place = |board: &Board, i| {
        let hit = board.hits.iter().find(|h| h.zone == Zone::Seat(i));
        hit.unwrap().label.clone()
    };
    desk.pads(&there, 3.);
    assert!(place(&paint(&desk, &mut art).0, 2).contains("to join"));
    there.remove(0);
    desk.pads(&there, 4.);
    let board = shoot(&desk, &mut art, "lobby-lost");
    assert!(
        !place(&board, 2).contains("to join"),
        "{}",
        place(&board, 2)
    );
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
        if n == 1 {
            // The mission itself is chosen: "Play" says that it does not go on from the checkpoint.
            assert!(!says(&board, "from the beginning"));
            choose_mode(&mut desk, "campaign");
            assert!(says(
                &shoot(&desk, &mut art, "lobby-anew"),
                "from the beginning"
            ));
            // The longest words there can be: an older one has much more play in it.
            let room = desk.front.menu().unwrap();
            room.focus = Zone::Continue;
            let saved = &mut room.progress[0];
            (saved.difficulty, saved.played) = (3, Some(200 * 60));
            saved.instead = Some("Dec 28, 20:15".into());
            let board = shoot(&desk, &mut art, "lobby-instead");
            assert!(says(&board, "Dec 28, 20:15, after 200 minutes of play"));
            // Its note is damaged: nobody goes on in Normal without knowing it.
            let saved = &mut desk.front.menu().unwrap().progress[0];
            (saved.difficulty, saved.skulls, saved.guessed) = (1, 0, true);
            let board = shoot(&desk, &mut art, "lobby-guessed");
            assert!(says(&board, "It goes on in Normal, without skulls."));
        }
        let gone = there.split_off(1);
        desk.pads(&gone, 21.);
        shoot(&desk, &mut art, &format!("lobby-{n}-gone"));
    }
}

/// No page names a button that the controller in hand does not have, and all name the one that is in use.
fn the_signs_are_those_of_the_controller_in_hand() {
    use hn_input::Kind;
    let scratch = Scratch::new("paint-signs");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    let mut both = pads(2, 0);
    both[1].kind = Some(Kind::DualSense);
    let mut now = 1.;
    let mut press = |desk: &mut Desk, both: &mut Vec<Device>, i: usize, button| {
        for buttons in [0, button, 0] {
            both[i].pad.buttons = buttons;
            now += 0.4;
            desk.pads(both, now);
        }
    };
    for i in 0..2 {
        press(&mut desk, &mut both, i, Control::SOUTH);
    }
    let room = desk.front.menu().unwrap();
    (room.in_game, room.last_input_pad) = (true, None);
    press(&mut desk, &mut both, 1, Control::START);
    let board = shoot(&desk, &mut art, "signs-second-player");
    assert!(says(&board, "✕: Select") && says(&board, "○: Resume"));
    // Nobody is offered to go on without a player at one press.
    desk.pads(&both[1..], 20.);
    desk.pads(&both[..1], 21.);
    let board = shoot(&desk, &mut art, "signs-missing-player");
    assert!(says(&board, "Select") && !says(&board, "Resume"));

    for kind in [
        Kind::GameCube,
        Kind::JoyConLeft,
        Kind::JoyCon2Right,
        Kind::Generic,
        Kind::Steam,
    ] {
        let scratch = Scratch::new("paint-signs");
        let mut desk = self::desk(&scratch);
        ready(&mut desk);
        let mut one = pads(1, 0);
        one[0].kind = Some(kind);
        press(&mut desk, &mut one, 0, Control::SOUTH);
        // What an Xbox controller has in its place.
        let foreign = ["LS", "RS", "LT", "RT", "LB", "RB", "View", "?:"];
        let own: Vec<_> = hn_input::Control::ALL
            .iter()
            .filter_map(|c| kind.glyph(*c))
            .map(|g| g.label)
            .collect();
        for page in [ScreenPage::Lobby, ScreenPage::Guide, ScreenPage::Controls] {
            for classic in [false, true] {
                let room = desk.front.menu().unwrap();
                room.open(page);
                room.plan.options.pads[0].classic_scope = classic;
                let board = shoot(
                    &desk,
                    &mut art,
                    &format!("signs-{kind:?}-{page:?}-{classic}"),
                );
                for word in foreign.iter().filter(|w| !own.contains(w)) {
                    let named = board
                        .reading
                        .iter()
                        .find(|(_, t)| t.split([' ', ',', '.']).any(|part| part == *word));
                    assert!(named.is_none(), "{kind:?} {page:?}: {word} in {named:?}");
                }
                if kind == Kind::GameCube {
                    let right = board
                        .reading
                        .iter()
                        .find(|(_, t)| t.contains("ight stick click"));
                    assert!(right.is_none(), "{page:?}: {right:?}");
                }
                if kind == Kind::GameCube && page == ScreenPage::Guide {
                    assert!(says(&board, "Grenade.") && says(&board, "Scope."));
                }
            }
        }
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
                    ..Progress::default()
                }];
                assert!(has(&paint(&desk, &mut art).0, Zone::Continue));
                // The two things there can be to say after a match, in one line.
                let next = format!("Mission complete. Next: {}. {LEFT_OUT}", level.name);
                desk.front.menu().unwrap().flash(next.as_str(), 8.);
                assert!(says(&paint(&desk, &mut art).0, &next));
                desk.front.menu().unwrap().notice.clear();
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

fn what_the_game_refuses_fits_below_the_buttons() {
    let scratch = Scratch::new("paint-refused");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    join(&mut desk, 2);
    // The longest names there are together: the sentence must not lose its end, which says what helps.
    let names = |o: &Offer| o.rule_name.chars().count();
    let all = offers(&data());
    let megalo = |o: &&Offer| ["haloreach", "halo4", "groundhog"].contains(&&*o.game);
    let longest = all.iter().filter(megalo).max_by_key(|o| names(o)).unwrap();
    let room = desk.front.menu().unwrap();
    room.plan.expanded(true);
    title(&mut room.plan, &longest.game);
    mode(&mut room.plan, &longest.mode);
    let rule = room.plan.rules.iter().position(|r| r.file == longest.rule);
    room.plan.change_rule(rule.unwrap());
    let long = |m: &Level| m.layouts.iter().map(|l| l.name.chars().count()).max();
    let maps = room.plan.maps.iter().enumerate();
    let map = maps.max_by_key(|(_, m)| long(m)).unwrap().0;
    room.plan.change_map(map);
    let layouts = room.plan.layouts.iter().enumerate();
    let layout = layouts
        .max_by_key(|(_, l)| l.name.chars().count())
        .unwrap()
        .0;
    room.plan.change_layout(layout);
    let choice = room.plan.saved();
    desk.refused(20.);
    let room = desk.front.room();
    assert_eq!(room.plan.saved(), choice);
    paint(&desk, &mut art);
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

/// Every sentence that the page for connecting can show, with this app pairing all kinds itself and without, and the list
/// of the known ones.
fn connecting_paints_in_every_state() {
    use hn_input::{
        DeviceId, DeviceStatus, Kind,
        finding::{Caller, Heard, Listed, Pair, Spot},
        pairing::{Bluetooth, Method},
    };
    let scratch = Scratch::new("paint-connecting");
    let (mut desk, mut art) = (desk(&scratch), art());
    ready(&mut desk);
    // The longest name of all.
    let long = Kind::ALL
        .into_iter()
        .max_by_key(|k| k.name().len())
        .unwrap();
    let call = |n, kind, known| Caller {
        spot: Spot::new(n),
        kind,
        known,
    };
    let mut now = 1.;
    for classic in [false, true] {
        let mut shot = |desk: &mut Desk, name: &str| {
            shoot(desk, &mut art, &format!("connect-{classic}-{name}"))
        };
        let mut wait = |desk: &mut Desk, heard: &Heard, state, seconds: f64| {
            let end = now + seconds;
            while now < end {
                now += 0.25;
                desk.pads(&[], now);
                desk.air(heard.clone());
                desk.controllers(vec![], state);
            }
        };
        let open = |desk: &mut Desk| {
            let room = desk.front.menu().unwrap();
            room.open(ScreenPage::Lobby);
            room.connecting = Connecting::new(classic);
            desk.press(Zone::Connect);
        };
        let quiet = Heard::default();
        let states = [
            Bluetooth::Unknown,
            Bluetooth::Asking,
            Bluetooth::On,
            Bluetooth::Off,
            Bluetooth::Denied,
            Bluetooth::NotPossible,
        ];
        for (i, state) in states.into_iter().enumerate() {
            open(&mut desk);
            wait(&mut desk, &quiet, state, 0.5);
            let board = shot(&mut desk, &format!("kinds-{i}"));
            assert!(has(&board, Zone::KnownPads));
            for (m, method) in Method::ALL.into_iter().enumerate() {
                desk.press(Zone::Method(m));
                wait(&mut desk, &quiet, state, 0.5);
                shot(&mut desk, &format!("steps-{}-{i}", method.guide().tab));
                // And after a long wait.
                wait(&mut desk, &quiet, state, 46.);
                shot(&mut desk, &format!("steps-{}-{i}-late", method.guide().tab));
            }
        }
        for kind in [Kind::Switch2Pro, Kind::JoyCon2Right, Kind::DualSense, long] {
            let mut heard = Heard {
                callers: vec![call(7, kind, false)],
                ..Heard::default()
            };
            open(&mut desk);
            wait(&mut desk, &heard, Bluetooth::On, 2.);
            shot(&mut desk, &format!("soon-{kind:?}"));
            wait(&mut desk, &heard, Bluetooth::On, 8.);
            shot(&mut desk, &format!("pairing-{kind:?}"));
            heard.pair = Pair::Failed;
            wait(&mut desk, &heard, Bluetooth::On, 6.);
            let board = shot(&mut desk, &format!("failed-{kind:?}"));
            let ours = classic || Method::of(kind) == Method::Switch2;
            assert_eq!(has(&board, Zone::Caller(Spot::new(7))), ours);
            heard.callers = vec![call(8, kind, true)];
            open(&mut desk);
            wait(&mut desk, &heard, Bluetooth::On, 2.);
            shot(&mut desk, &format!("known-{kind:?}"));
        }
        let heard = Heard {
            callers: [Kind::Switch2Pro, Kind::JoyCon2Left, Kind::GameCube, long]
                .into_iter()
                .enumerate()
                .map(|(n, kind)| call(n as u64 + 1, kind, false))
                .collect(),
            ..Heard::default()
        };
        open(&mut desk);
        wait(&mut desk, &heard, Bluetooth::On, 2.);
        let board = shot(&mut desk, "several");
        assert!(
            has(&board, Zone::Caller(Spot::new(3))) && !has(&board, Zone::Caller(Spot::new(4)))
        );
    }
    // The list, with all there can be to say, and empty.
    let mut there = vec![];
    for (n, kind) in Kind::ALL.into_iter().enumerate() {
        there.push(DeviceStatus {
            id: DeviceId::made_up(n as u64),
            name: kind.name().into(),
            kind,
            player: (n < 3).then_some(n),
            battery: (n % 2 == 0).then_some(hn_input::Battery {
                level: 0.08 * n as f32,
                charging: n % 4 == 0,
            }),
            ..DeviceStatus::made_up()
        });
    }
    let listed = Kind::ALL.into_iter().enumerate().map(|(n, kind)| Listed {
        spot: Spot::new(n as u64 + 100),
        name: "Some gamepad with a long name of its own".into(),
        kind,
        connected: n % 5 == 0,
    });
    let heard = Heard {
        listed: listed.collect(),
        ..Heard::default()
    };
    desk.press(Zone::Connect);
    desk.press(Zone::KnownPads);
    for (name, there, heard) in [
        ("empty", vec![], Heard::default()),
        ("away", vec![], heard.clone()),
        ("all", there, heard),
    ] {
        now += 1.;
        desk.pads(&pads(2, 0), now);
        desk.air(heard);
        desk.controllers(there, Bluetooth::On);
        let count = desk.front.room().actions().len();
        for i in (0..count).step_by(5) {
            desk.front.menu().unwrap().cursor = i;
            shoot(&desk, &mut art, &format!("known-{name}-{i}"));
        }
    }
    // The page about macOS's questions, and the lobby behind another app.
    for (i, state) in [
        Bluetooth::Unknown,
        Bluetooth::Asking,
        Bluetooth::On,
        Bluetooth::Off,
        Bluetooth::Denied,
        Bluetooth::NotPossible,
    ]
    .into_iter()
    .enumerate()
    {
        let room = desk.front.menu().unwrap();
        room.open(ScreenPage::Setup);
        room.connecting.bluetooth = state;
        shoot(&desk, &mut art, &format!("setup-{i}"));
    }
    desk.front.menu().unwrap().open(ScreenPage::Lobby);
    desk.set_away(true);
    let board = shoot(&desk, &mut art, "lobby-behind");
    assert!(says(&board, "ANOTHER APP IS IN FRONT"));
}

/// Quitting while the graphics are being prepared.
fn getting_ready_can_be_left_by_controller() {
    let scratch = Scratch::new("paint-early-quit");
    let (mut desk, mut art) = (desk(&scratch), art());
    desk.line(
        &Report::Rebuild {
            why: Why::FirstStart,
            total: 9,
        }
        .to_line(),
        0.,
    )
    .unwrap();
    let board = shoot(&desk, &mut art, "preparing");
    assert!(!says(&board, "Hold to quit"), "nobody has a controller");
    desk.pads(&pads(1, 0), 1.);
    let board = shoot(&desk, &mut art, "preparing-pad");
    assert!(says(&board, "Hold to quit"));
    desk.pads(&pads(1, Control::EAST), 2.);
    desk.pads(&pads(1, Control::EAST), 2.4);
    assert!(desk.is_moving());
    shoot(&desk, &mut art, "preparing-quitting");
}

fn main() {
    let tests: [(&str, fn()); 15] = [
        ("the_long_messages_fit", the_long_messages_fit),
        (
            "connecting_paints_in_every_state",
            connecting_paints_in_every_state,
        ),
        (
            "getting_ready_can_be_left_by_controller",
            getting_ready_can_be_left_by_controller,
        ),
        ("a_message_covers_no_line", a_message_covers_no_line),
        (
            "only_the_lost_players_place_asks_for_a_press",
            only_the_lost_players_place_asks_for_a_press,
        ),
        (
            "the_signs_are_those_of_the_controller_in_hand",
            the_signs_are_those_of_the_controller_in_hand,
        ),
        ("every_name_fits", every_name_fits),
        (
            "what_the_game_refuses_fits_below_the_buttons",
            what_the_game_refuses_fits_below_the_buttons,
        ),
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
