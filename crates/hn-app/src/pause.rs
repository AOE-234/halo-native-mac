//! What lies over a match: the picture while it loads, and the players' menu over the stopped game. A see-through window
//! above the game's, there only while one of them is, so the game itself is always shown the direct way.
use crate::{live, options::Folders, others::Others};
use block2::RcBlock;
use hn_abi::{HostError, HostResult, InputHost};
use hn_input::{Input, Kind, Native};
use hn_menu::{
    CollectionData, Command, Device, Holder, LaunchRequest, MatchPlan, PadStyle, Places, Room,
    ScreenPage, Since, Zone,
    ui::{Artwork, Board},
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    time::Instant,
};

/// What the player chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open,
    Resume,
    SaveMap,
    Restart,
    Leave,
}

pub struct Page {
    room: Rc<RefCell<Room>>,
    art: RefCell<Artwork>,
    board: RefCell<Board>,
    pressed: Cell<Option<Zone>>,
    key: Cell<u16>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Page]
    struct PageView;
    unsafe impl NSObjectProtocol for PageView {}
    impl PageView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool {
            true
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let page = self.ivars();
            let size = self.bounds().size;
            // A callback must not panic: a busy value is painted next time.
            if let (Ok(room), Ok(mut art)) = (page.room.try_borrow(), page.art.try_borrow_mut()) {
                let board = art.draw(&room, size.width, size.height);
                if let Ok(mut old) = page.board.try_borrow_mut() {
                    *old = board;
                }
            }
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let at = self.convertPoint_fromView(event.locationInWindow(), None);
            let page = self.ivars();
            // A callback must not panic: a click while it is painted is not taken.
            if let Ok(board) = page.board.try_borrow() {
                page.pressed.set(board.hit(at.x, at.y));
            }
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.ivars().key.set(event.keyCode() + 1);
        }
    }
);

define_class!(
    // SAFETY: NSWindow may be subclassed; only a getter is changed.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    struct PageWindow;
    impl PageWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

/// Another app has to be in front this long: a notice that comes and goes is no reason to stop a match.
const AWAY: f64 = 0.4;
/// What is held down when the app goes away is not a press to come back.
const SETTLE: f64 = 0.3;

/// So long a match that comes over the lobby may take to get the front.
const COMES: f64 = 2.;

/// Another app is in front.
#[derive(Default)]
struct Away {
    /// Not before this: macOS still brings the match to the front.
    from: f64,
    /// Since when, as this app's clock says.
    since: Option<f64>,
    /// The buttons each place holds, once the controllers are heard again.
    held: Vec<(usize, u16)>,
}
impl Away {
    /// Is it time to stop the match?
    fn is_long(&mut self, active: bool, now: f64) -> bool {
        if active {
            *self = Self::default();
            return false;
        }
        now - *self.since.get_or_insert(now) >= AWAY && now >= self.from
    }
    /// Has somebody pressed a button since? `there` is every controller, `since` when they are heard again.
    fn is_called(&mut self, there: &[Device], heard_for: f64) -> bool {
        let before = |place| {
            let of = self.held.iter().find(|(p, _)| *p == place);
            of.map_or(0, |(_, buttons)| *buttons)
        };
        let fresh = |d: &Device| d.pad.buttons & !before(d.place) != 0;
        let called = heard_for >= SETTLE && there.iter().any(fresh);
        self.held = there.iter().map(|d| (d.place, d.pad.buttons)).collect();
        called
    }
}

pub struct Pause {
    main: MainThreadMarker,
    room: Rc<RefCell<Room>>,
    view: Retained<PageView>,
    window: Retained<PageWindow>,
    /// The game's own window, once there is one.
    game: Option<Retained<NSWindow>>,
    shown: bool,
    /// The mouse's pointer is there, for whoever wants it in the menu.
    pointer: bool,
    /// The Escape key of the game's own window, which has no page to hear it.
    escape: Rc<Cell<bool>>,
    listener: Option<Retained<AnyObject>>,
    began: Instant,
    places: Places,
    set_up: bool,
    /// What was changed after this is saved.
    since: Since,
    writer: hn_menu::Writer,
    /// A player changed how a controller works.
    changed: bool,
    /// What the match was last told that each player holds.
    kinds: [Option<Kind>; 4],
    /// The next tick opens the menu, because somebody's controller did not come.
    missing: bool,
    /// The same, because the players see nothing of the game.
    blind: bool,
    away: Away,
    /// Since when controllers are heard behind another app, or would be if that were not perhaps a game.
    heard: Option<f64>,
    others: Others,
    listening: bool,
    /// The controllers as they were painted last, and when the last picture of the loading page was.
    painted: Vec<Device>,
    moved: f64,
}

impl Pause {
    /// For the match of this request. Made before the match, shown later.
    pub fn new(folders: &Folders, request: &LaunchRequest) -> HostResult<Self> {
        let failed = |e: String| HostError(e);
        let main = MainThreadMarker::new()
            .ok_or_else(|| HostError("the menu needs the main thread".into()))?;
        // A window needs it, and this one may be the first.
        NSApplication::sharedApplication(main);
        let places = Places::open(&folders.private, &folders.game).map_err(failed)?;
        let mut data = CollectionData::load(folders.menu.join("Content.json")).map_err(failed)?;
        data.games.retain(|g| g.id == request.game);
        // The lobby kept the choice this match was started with.
        let (memory, _) = places.recall();
        let set_up = memory.set_up;
        let mut room = Room::new(MatchPlan::from_memory(data, memory, places.creations()));
        let since = Since::now(&room.plan, set_up);
        room.in_game = true;
        room.party.menu_on_press();
        for (name, player) in room.names.iter_mut().zip(&request.players) {
            name.clone_from(&player.called);
        }
        room.film = request.film.is_some();
        room.busy_text = "Loading…".into();
        // Nobody's controller is here yet. Each takes its seat when it comes, and until then nobody is missed.
        let seat = |s: &hn_menu::SeatRequest| {
            let mut seat = hn_menu::Seat::new(Device {
                place: s.controller.into(),
                name: s.name.clone(),
                twin: s.twin,
                kind: s.kind,
                ids: s.ids.clone(),
                ..Device::default()
            });
            seat.online = false;
            seat
        };
        room.party.seats = request.players.iter().map(seat).collect();
        room.sync_party_size();
        let room = Rc::new(RefCell::new(room));

        let art = Artwork::new(&folders.menu).map_err(failed)?;
        let view = PageView::alloc(main).set_ivars(Page {
            room: room.clone(),
            art: RefCell::new(art),
            board: RefCell::default(),
            pressed: Cell::new(None),
            key: Cell::new(0),
        });
        let frame = screen_frame(main);
        let inside = NSRect::new(NSPoint::ZERO, frame.size);
        // SAFETY: the initialisers of both classes, with their own arguments.
        let (view, window): (Retained<PageView>, Retained<PageWindow>) = unsafe {
            let window = PageWindow::alloc(main).set_ivars(());
            (
                msg_send![super(view), initWithFrame: inside],
                msg_send![super(window), initWithContentRect: frame,
                    styleMask: NSWindowStyleMask::Borderless, backing: NSBackingStoreType::Buffered, defer: false],
            )
        };
        // SAFETY: we keep the window ourselves.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenAuxiliary);
        window.setContentView(Some(&view));
        let escape = Rc::new(Cell::new(false));
        let heard = escape.clone();
        let listen = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit hands over a live event.
            let key = unsafe { event.as_ref() }.keyCode();
            heard.set(heard.get() || key == 53);
            event.as_ptr()
        });
        // SAFETY: the block gives back the event it got. It is only called on the main thread.
        let listener = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &listen)
        };
        Ok(Self {
            main,
            room,
            view,
            window,
            game: None,
            shown: false,
            pointer: false,
            escape,
            listener,
            began: Instant::now(),
            places,
            set_up,
            since,
            writer: Default::default(),
            changed: false,
            kinds: [None; 4],
            missing: false,
            blind: false,
            away: Away::default(),
            heard: None,
            others: Others::default(),
            listening: false,
            painted: vec![],
            moved: 0.,
        })
    }

    /// The players' menu is open.
    pub fn is_open(&self) -> bool {
        self.room.borrow().show_menu
    }
    /// Every player's controller is there.
    pub fn is_complete(&self) -> bool {
        self.room.borrow().party.missing().is_none()
    }
    /// Who holds which controller now, in player order.
    pub fn holders(&self) -> Vec<Holder> {
        let room = self.room.borrow();
        let holder = |s: &hn_menu::Seat| Holder {
            name: s.device.name.clone(),
            twin: s.device.twin,
            ids: s.device.ids.clone(),
            kind: s.device.kind,
        };
        room.party.seats.iter().map(holder).collect()
    }
    /// How every player likes their controller, if that has changed since the last call.
    pub fn take_styles(&mut self) -> Option<Vec<PadStyle>> {
        let room = self.room.borrow();
        std::mem::take(&mut self.changed).then(|| room.plan.options.pads.clone())
    }

    /// The players whose controller is of another kind than at the last call.
    pub fn take_kinds(&mut self) -> Vec<(usize, Kind)> {
        let room = self.room.borrow();
        let mut new = vec![];
        for (i, seat) in room.party.seats.iter().enumerate().take(4) {
            if seat.online && seat.device.kind != self.kinds[i] {
                self.kinds[i] = seat.device.kind;
                new.extend(seat.device.kind.map(|kind| (i, kind)));
            }
        }
        new
    }

    /// The match loads: the same page that the lobby showed. The game's window has to be there.
    pub fn load(&mut self) {
        self.show();
        // Also when it was the menu's window until now: nothing here is there to be clicked.
        self.point(false);
        self.view.setNeedsDisplay(true);
        // Now, not when events are handled next: the engine starts first.
        self.view.displayIfNeeded();
    }
    /// The match loads, and the lobby's page is still there to say so.
    pub fn load_under_the_lobby(&mut self) {
        self.find_game();
        self.away.from = self.began.elapsed().as_secs_f64() + COMES;
    }
    /// The game shows its own picture from here on.
    pub fn loaded(&mut self) {
        let mut room = self.room.borrow_mut();
        room.busy_text.clear();
        let open = room.show_menu;
        drop(room);
        if !open {
            self.hide();
        }
    }
    pub fn is_loading(&self) -> bool {
        !self.room.borrow().busy_text.is_empty()
    }
    /// Somebody's controller did not come. The menu says whose.
    pub fn miss(&mut self) {
        self.missing = true;
    }
    /// The players see nothing of the game. It stops, and they choose.
    pub fn stop_blind(&mut self) {
        self.blind = true;
    }
    /// The game's window was closed, not only hidden or covered.
    pub fn is_closed(&self) -> bool {
        let app = NSApplication::sharedApplication(self.main);
        let gone = |w: &Retained<NSWindow>| !w.isVisible() && !w.isMiniaturized();
        !app.isHidden() && self.game.as_ref().is_some_and(gone)
    }

    /// Looks at the controllers, mouse and keyboard. Gives what the match has to do, if anything. The game has to stand
    /// still from [`Choice::Open`] to [`Choice::Resume`].
    pub fn tick(&mut self, native: Option<&Native>, input: &Input) -> Option<Choice> {
        let now = self.began.elapsed().as_secs_f64();
        let page = self.view.ivars();
        let (mut zone, mut key) = (page.pressed.take(), page.key.take());
        let there = live::devices(native, input);
        let shared = self.room.clone();
        let mut room = shared.borrow_mut();
        room.now = now;
        if let Err(e) = self.writer.poll(&mut self.since) {
            room.flash(format!("Couldn’t save settings. {e}"), 5.);
        }
        let was_open = room.show_menu;
        // A menu that another app opens is a menu like any other.
        let was_away = room.away;
        self.mind_others(&mut room, &there, native, now);
        // Not outside of a tick, which tells the match to stand still.
        if std::mem::take(&mut self.missing)
            && let Some(player) = room.party.missing().filter(|_| !room.show_menu)
        {
            room.menu(player);
        }
        if std::mem::take(&mut self.blind) && !room.show_menu {
            room.menu(0);
        }
        // In the open menu its own page hears the key.
        let loading = !room.busy_text.is_empty();
        if self.escape.take() && !was_open && !room.show_menu && !loading {
            room.menu(0);
        }
        if was_away {
            // The first press only brings the match back.
            (zone, key) = (None, 0);
        }
        let accept = !room.stopping && !was_away && !room.away;
        let moved = self.look_at(&room, &there);
        let mut actions = room.party.update(there, now, true, was_open, accept);
        if loading && !was_open {
            // There is nothing to stop yet. Whoever is missing then is missed when it has loaded.
            use hn_menu::InputAction::{End, Lost, Menu};
            actions.retain(|a| !matches!(a, Menu(_) | Lost(_) | End));
        }
        room.accept(actions);
        room.tick();
        // Somebody may have gone on with a spare controller: it takes the place, the light and the motors.
        for (a, b) in room.settle_places() {
            if let Some(native) = native {
                native.hub().swap_players(a, b);
            }
        }
        if let Some(zone) = zone.filter(|_| was_open) {
            room.act(zone);
        }
        room.keys |= was_open && key != 0;
        match key {
            0 => {}
            124 if was_open => room.move_by(-1, 0),
            125 if was_open => room.move_by(1, 0),
            126 if was_open => room.move_by(0, 1),
            127 if was_open => room.move_by(0, -1),
            37 | 77 if was_open => room.activate_current(),
            54 if was_open => room.back(),
            _ => {}
        }
        let commands = std::mem::take(&mut room.commands);
        let repaint = moved || !commands.is_empty() || was_away != room.away;
        let mut choice = (room.show_menu && !was_open).then_some(Choice::Open);
        for command in commands {
            choice = match command {
                Command::Resume => Some(Choice::Resume),
                Command::SaveMap => Some(Choice::SaveMap),
                Command::Restart => Some(Choice::Restart),
                Command::Leave => Some(Choice::Leave),
                Command::Volume(volume) => {
                    hn_audio::set_user_volume(f32::from(volume) / 100.0);
                    choice
                }
                Command::Save => {
                    self.keep(&mut room);
                    choice
                }
                _ => choice,
            };
        }
        // By whatever way the menu is left, everybody has the controls they chose, and the file has them too.
        if matches!(
            choice,
            Some(Choice::Resume | Choice::Restart | Choice::Leave)
        ) {
            self.keep(&mut room);
            if let Err(e) = self.writer.flush(&mut self.since) {
                room.flash(format!("Couldn’t save settings. {e}"), 5.);
            }
        }
        match choice {
            Some(Choice::Resume) => room.show_menu = false,
            Some(Choice::SaveMap) => room.saving_map = true,
            Some(Choice::Restart | Choice::Leave) => {
                room.stopping = true;
                room.show_menu = false;
                room.busy_text = match choice {
                    Some(Choice::Restart) => "Starting again…".into(),
                    _ => "Back to the lobby…".into(),
                };
            }
            _ => {}
        }
        if was_open {
            // Stop the game's motors throughout pause. Only the short opt-in
            // confirmation can run, and never past Resume or a disconnect.
            for (place, on) in room.motor_pulses().into_iter().enumerate() {
                if on {
                    input.rumble(place, 19500, 13500);
                } else if input.running_motors(place) != Default::default() {
                    input.rumble(place, 0, 0);
                }
            }
        }
        drop(room);
        match choice {
            Some(Choice::Open) => self.show(),
            Some(Choice::Resume) if !self.is_loading() => self.hide(),
            Some(Choice::Restart | Choice::Leave) => self.load(),
            _ => {}
        }
        if self.shown {
            self.paint(repaint || choice.is_some(), now);
        }
        choice
    }

    /// Writes the settings and choices to the file, and has the match take the controls over.
    fn keep(&mut self, room: &mut Room) {
        self.changed = true;
        let since = &mut self.since;
        if let Err(e) = self
            .writer
            .request(&self.places, &room.plan, self.set_up, since)
        {
            room.flash(format!("This was not saved. {e}"), 5.);
        }
    }

    /// Another app came to the front, or somebody wants to come back from it.
    fn mind_others(
        &mut self,
        room: &mut Room,
        there: &[Device],
        native: Option<&Native>,
        now: f64,
    ) {
        let app = NSApplication::sharedApplication(self.main);
        let Some(native) = native.filter(|_| self.game.is_some() && !room.stopping) else {
            return;
        };
        let long = self.away.is_long(app.isActive(), now);
        // The buttons may be for another game. Then nothing is heard, and nothing comes over it.
        let who = self.others.look(app.isActive(), None, None);
        let listen = self.heard.is_some() && who.may_be_left();
        if listen != std::mem::replace(&mut self.listening, listen) {
            native.set_background(listen);
            self.heard = Some(now);
        }
        if let Some(since) = self.heard {
            let called = self.away.is_called(there, now - since) && room.away && listen;
            if called {
                self.to_front(&app);
            }
            if called || app.isActive() {
                // Coming to the front takes macOS a moment.
                self.away = Away::default();
                native.set_background(false);
                (self.heard, room.away, self.listening) = (None, false, false);
                room.party.handoff(now);
            }
        } else if long && room.busy_text.is_empty() {
            if !room.show_menu {
                room.menu(0);
            }
            room.away = true;
            // From the next look on, if it may.
            self.heard = Some(now);
        }
    }
    fn to_front(&self, app: &NSApplication) {
        app.unhide(None);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        if let Some(game) = &self.game {
            game.makeKeyAndOrderFront(None);
        }
        self.window.makeKeyAndOrderFront(None);
    }

    /// Has something about the controllers changed that the page shows?
    fn look_at(&mut self, room: &Room, there: &[Device]) -> bool {
        let fine = matches!(room.page, ScreenPage::Controls);
        let same = |(a, b): (&Device, &Device)| a.looks_like(b, fine);
        let moved = self.painted.len() != there.len() || !self.painted.iter().zip(there).all(same);
        if moved {
            self.painted.clear();
            self.painted.extend_from_slice(there);
        }
        moved
    }
    /// The whole page when it changed, else the part that moves by itself.
    fn paint(&mut self, whole: bool, now: f64) {
        let room = self.room.borrow();
        let over = now >= room.notice_until && self.moved < room.notice_until;
        if whole || over {
            self.view.setNeedsDisplay(true);
        } else if room.is_moving() && now - self.moved >= 1. / 60. {
            let page = self.view.ivars();
            match page.board.try_borrow().ok().and_then(|b| b.moving) {
                Some(part) => self.view.setNeedsDisplayInRect(NSRect::new(
                    NSPoint::new(part.x, part.y),
                    NSSize::new(part.width, part.height),
                )),
                None => self.view.setNeedsDisplay(true),
            }
        } else {
            return;
        }
        self.moved = now;
        drop(room);
        self.view.displayIfNeeded();
    }

    /// Escape, without a hand on the keyboard. For checks.
    pub fn press_escape(&self) {
        if self.is_open() {
            self.view.ivars().key.set(54);
        } else {
            self.escape.set(true);
        }
    }

    /// A line on the open menu.
    pub fn tell(&self, words: &str) {
        self.room.borrow_mut().flash(words, 12.);
    }

    /// What became of saving a Forge map.
    pub fn saved(&self, words: &str) {
        let mut room = self.room.borrow_mut();
        room.saving_map = false;
        room.flash(words, 5.);
    }

    /// The game's window: the one that is not ours. It may not be the key window, or the app not in front.
    fn find_game(&mut self) {
        let app = NSApplication::sharedApplication(self.main);
        let ours: &NSWindow = &self.window;
        let other = |w: &Retained<NSWindow>| !std::ptr::eq::<NSWindow>(&**w, ours) && w.isVisible();
        let first = [app.keyWindow(), app.mainWindow()];
        let found = first.into_iter().flatten().find(other);
        self.game = found.or_else(|| app.windows().iter().find(other));
    }

    fn show(&mut self) {
        if self.shown {
            return;
        }
        if self.game.is_none() {
            self.find_game();
        }
        match &self.game {
            Some(game) => {
                self.window.setFrame_display(game.frame(), false);
                // SAFETY: two live windows of this program, and the upper one is taken away again in `hide`.
                unsafe { game.addChildWindow_ordered(&self.window, NSWindowOrderingMode::Above) };
            }
            // Nobody may be left with a stopped game and no menu.
            None => {
                self.window.setFrame_display(screen_frame(self.main), false);
                self.window.setLevel(NSMainMenuWindowLevel + 3);
            }
        }
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.view));
        self.view.setNeedsDisplay(true);
        self.shown = true;
        self.point(self.is_open());
    }
    /// macOS counts how often the pointer was hidden, so it is only told what is new.
    fn point(&mut self, on: bool) {
        if std::mem::replace(&mut self.pointer, on) != on {
            match on {
                true => NSCursor::unhide(),
                false => NSCursor::hide(),
            }
        }
    }

    /// For good, with the game's window, and without bringing that to the front.
    pub fn put_away(&mut self) {
        if std::mem::take(&mut self.shown) {
            if let Some(game) = &self.game {
                game.removeChildWindow(&self.window);
            }
            self.window.orderOut(None);
        }
    }
    fn hide(&mut self) {
        if !std::mem::take(&mut self.shown) {
            return;
        }
        if let Some(game) = &self.game {
            game.removeChildWindow(&self.window);
        }
        self.window.orderOut(None);
        if let Some(game) = &self.game {
            game.makeKeyAndOrderFront(None);
        }
        self.point(false);
    }
}

fn screen_frame(main: MainThreadMarker) -> NSRect {
    NSScreen::mainScreen(main).map_or(NSRect::ZERO, |s| s.frame())
}

impl Drop for Pause {
    fn drop(&mut self) {
        // The game's window shows the pointer again when it closes, and counts on finding it hidden.
        self.point(false);
        if let Some(listener) = self.listener.take() {
            // SAFETY: the listener of this value, taken away once.
            unsafe { NSEvent::removeMonitor(&listener) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_menu::Control;

    #[test]
    fn a_short_visit_of_another_app_stops_nothing() {
        let mut away = Away::default();
        assert!(!away.is_long(false, 1.));
        assert!(!away.is_long(false, 1.3));
        assert!(!away.is_long(true, 1.35));
        assert!(!away.is_long(false, 1.5));
        assert!(away.is_long(false, 1.6 + AWAY));
    }

    #[test]
    fn a_match_that_is_still_coming_to_the_front_is_not_away() {
        let coming = || Away {
            from: 3.,
            ..Away::default()
        };
        let mut away = coming();
        assert!((10..=30).all(|n| !away.is_long(false, f64::from(n) / 10. - 0.1)));
        assert!(!away.is_long(true, 2.95));
        // It was there, so this is another app.
        assert!(!away.is_long(false, 3.) && away.is_long(false, 3.1 + AWAY));
        // It never came: somebody has left the lobby.
        let mut away = coming();
        assert!(!away.is_long(false, 1.) && away.is_long(false, 3.));
    }
    #[test]
    fn only_a_new_press_calls_the_match_back() {
        let pad = |place, buttons| {
            let mut d = Device {
                place,
                ..Device::default()
            };
            d.pad.buttons = buttons;
            d
        };
        let mut away = Away::default();
        // Player 1 was shooting when the other app came.
        assert!(!away.is_called(&[pad(0, 0), pad(1, 0)], 0.));
        assert!(!away.is_called(&[pad(0, Control::RB), pad(1, 0)], 0.1));
        assert!(!away.is_called(&[pad(0, Control::RB), pad(1, 0)], 1.));
        assert!(!away.is_called(&[pad(0, 0), pad(1, 0)], 2.));
        assert!(away.is_called(&[pad(0, 0), pad(1, Control::EAST)], 3.));
        assert!(!away.is_called(&[pad(0, 0), pad(1, Control::EAST)], 3.1));
    }
}
