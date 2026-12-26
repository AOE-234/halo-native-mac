//! What stands between a window and the menu: keys, mouse, controllers and report lines go in, and what the app has to
//! do comes out. No AppKit here, so a test drives it as the window does. After Halo Couch's `app/src/app.rs`.
use crate::{
    CollectionData, Command, Device, ENGINES, Ended, Front, HOLD, Holder, LaunchRequest,
    MatchField, MatchPlan, PadLabels, Places, Report, Room, Screen, ScreenPage, Stage, Zone,
    stop_words,
};
use hn_input::{
    DeviceStatus,
    pairing::{Bluetooth, Effect},
};
use std::sync::Arc;

/// What the app has to do now. The menu has done its own part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Start this match or film.
    Launch(Box<LaunchRequest>),
    /// The guide for connecting a controller asks for this: [`hn_input::Native::carry_out`].
    Controllers(Effect),
    /// Choose the places anew, or stop doing so: [`hn_input::Hub::begin_reorder`] and `end_reorder`.
    Reorder(bool),
    /// Start preparing again.
    TryAgain,
    /// The window was closed, or a player chose to quit.
    Quit,
}

#[derive(Debug)]
pub struct Desk {
    pub front: Front,
    pub places: Places,
    /// The screen a request is made for.
    pub screen: Screen,
    now: f64,
    /// Something on the screen changed since [`Self::take_changed`].
    changed: bool,
    outcomes: Vec<Outcome>,
    /// The page about macOS's questions was read, on this start or an earlier one.
    set_up: bool,
    /// The controllers as they were painted last.
    painted: Vec<Device>,
    /// Somebody used a controller since [`Self::take_pressed`].
    pressed: bool,
    /// The controllers before the menu is there: what each held, and whose "quit" is held since when.
    early: Vec<Device>,
    quitting: Option<(usize, f64)>,
}

impl Desk {
    /// With the settings, Forge maps and films that are in `places`.
    pub fn new(
        data: impl Into<Arc<CollectionData>>,
        places: Places,
        screen: Screen,
        now: f64,
    ) -> Self {
        let (memory, trouble) = places.recall();
        let set_up = memory.set_up;
        let plan = MatchPlan::from_memory(data, memory, places.creations());
        let mut desk = Self {
            front: Front::new(plan, now),
            places,
            screen,
            now,
            changed: true,
            outcomes: Vec::new(),
            set_up,
            painted: Vec::new(),
            pressed: false,
            early: Vec::new(),
            quitting: None,
        };
        let (films, progress) = (desk.places.films(ENGINES), desk.places.progress());
        let room = desk.front.room_mut();
        (room.films, room.progress) = (films, progress);
        room.now = now;
        if !set_up {
            room.open(ScreenPage::Setup);
        }
        if let Some(words) = trouble {
            room.flash(words, 8.);
        }
        room.commands.clear();
        desk
    }

    pub fn now(&self) -> f64 {
        self.now
    }
    pub fn ready(&self) -> bool {
        *self.front.prepare.stage() == Stage::Ready
    }
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    pub fn take_outcomes(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.outcomes)
    }
    /// Whether a controller was used: then nobody needs to see the mouse's pointer.
    pub fn take_pressed(&mut self) -> bool {
        std::mem::take(&mut self.pressed)
    }
    /// Something on the page moves by itself.
    pub fn is_moving(&self) -> bool {
        !self.ready() || self.front.room().is_moving()
    }
    /// How far "quit" is held on the page that says preparing failed, 0 to 1.
    pub fn quit_fraction(&self) -> f64 {
        let since = self.quitting.map(|(_, since)| since);
        since.map_or(0., |since| ((self.now - since) / HOLD).clamp(0., 1.))
    }
    /// The controller whose buttons a page before the menu names.
    pub fn early_pad(&self) -> Option<&Device> {
        self.early.first()
    }
    pub fn quit(&mut self) {
        self.outcomes.push(Outcome::Quit)
    }

    /// One line from the process that prepares the graphics. A bad or misplaced line changes nothing.
    pub fn line(&mut self, line: &str, now: f64) -> Result<(), String> {
        self.now = now;
        self.front.prepare.take(Report::from_line(line)?, now)?;
        self.changed = true;
        Ok(())
    }

    /// The controllers as they are now. Call it every tick, with all of them.
    pub fn pads(&mut self, devices: &[Device], now: f64) {
        let was_showing = {
            let room = self.front.room_mut();
            now < room.notice_until
        };
        self.now = now;
        if !self.ready() {
            self.early_pads(devices);
            return;
        }
        let room = self.front.room_mut();
        room.now = now;
        let fine = matches!(room.page, ScreenPage::Controls | ScreenPage::Guide);
        let same = |(a, b): (&Device, &Device)| a.looks_like(b, fine);
        let moved =
            self.painted.len() != devices.len() || !self.painted.iter().zip(devices).all(same);
        if moved {
            self.painted.clear();
            self.painted.extend_from_slice(devices);
        }
        let joining = room.party.ready() && !room.party.settled(now - 0.25);
        let actions = room
            .party
            .update(devices, now, room.in_game, room.show_menu, !room.stopping);
        self.pressed |= !actions.is_empty();
        room.accept(actions);
        room.tick();
        self.changed |= moved || joining || was_showing && now >= room.notice_until;
        self.carry_out();
    }

    /// Before the menu nobody has a seat, so every controller counts: "yes" or Start presses the one button there can
    /// be, and holding "back" quits.
    fn early_pads(&mut self, devices: &[Device]) {
        let before = std::mem::replace(&mut self.early, devices.to_vec());
        if !matches!(self.front.prepare.stage(), Stage::Failed(_)) {
            self.quitting = None;
            return;
        }
        let held = |list: &[Device], place: usize| {
            let d = list.iter().find(|d| d.place == place);
            d.map_or(0, |d| d.pad.buttons)
        };
        let mut again = false;
        for d in devices {
            let fresh = d.pad.buttons & !held(&before, d.place);
            self.pressed |= fresh != 0;
            again |= fresh & (d.confirm() | crate::Control::START) != 0;
            if fresh & d.cancel() != 0 {
                self.quitting.get_or_insert((d.place, self.now));
            }
        }
        if let Some((place, since)) = self.quitting {
            let d = devices.iter().find(|d| d.place == place);
            if d.is_none_or(|d| d.pad.buttons & d.cancel() == 0) {
                self.quitting = None
            } else if self.now - since >= HOLD {
                self.quitting = None;
                self.quit()
            }
        }
        if again {
            self.press(Zone::TryAgain)
        }
    }

    /// The same controllers as hn-input lists them, for the guide. Call it after [`Self::pads`]. Gives the pairs of
    /// places that hn-input has to swap, so that each player's number is the one their controller shows.
    pub fn controllers(
        &mut self,
        there: Vec<DeviceStatus>,
        bluetooth: Bluetooth,
    ) -> Vec<(usize, usize)> {
        let Some(room) = self.front.menu() else {
            return vec![];
        };
        self.changed |= room.controllers(there, bluetooth);
        let swaps = room.settle_places();
        self.carry_out();
        swaps
    }

    /// A click, or a screen reader's press.
    pub fn press(&mut self, zone: Zone) {
        if zone == Zone::TryAgain {
            if self.front.prepare.try_again(self.now) {
                self.changed = true;
                self.quitting = None;
                self.outcomes.push(Outcome::TryAgain);
            }
            return;
        }
        if zone == Zone::Quit {
            return self.quit();
        }
        let now = self.now;
        if let Some(room) = self.front.menu() {
            room.now = now;
            room.act(zone);
        }
        self.carry_out();
    }

    pub fn hover(&mut self, zone: Option<Zone>) {
        let room = self.front.room_mut();
        if room.hover != zone {
            room.hover = zone;
            self.changed = true;
        }
    }

    pub fn scroll(&mut self, lines: isize) {
        if let Some(room) = self.front.menu() {
            room.move_by(0, lines);
        }
        self.carry_out();
    }

    /// A key by macOS's number, with the text it types in lower case.
    pub fn key(&mut self, key: u16, shift: bool, text: &str) {
        if !self.ready() {
            // Return presses the one button there can be.
            if matches!(key, 36 | 76) {
                self.press(Zone::TryAgain);
            } else if key == 53 && matches!(self.front.prepare.stage(), Stage::Failed(_)) {
                self.quit();
            }
            return;
        }
        let now = self.now;
        let room = self.front.room_mut();
        if room.stopping {
            return;
        }
        room.now = now;
        self.changed |= !std::mem::replace(&mut room.keys, true);
        use ScreenPage as Page;
        match key {
            123 => room.move_by(-1, 0),
            124 => room.move_by(1, 0),
            125 => room.move_by(0, 1),
            126 => room.move_by(0, -1),
            36 | 76 => room.activate_current(),
            53 => room.back(),
            49 => room.menu(0),
            48 if room.page == Page::Controls => room.act(Zone::Tab((room.seat + 1) % 4)),
            48 if room.page == Page::Lobby => room.move_by(0, if shift { -1 } else { 1 }),
            _ => match text {
                "c" if matches!(room.page, Page::Lobby | Page::Match) => room.act(Zone::Controls),
                "h" | "?" if matches!(room.page, Page::Lobby | Page::Match) => {
                    room.act(Zone::Guide)
                }
                "p" if matches!(room.page, Page::Lobby | Page::Guide) => room.act(Zone::Connect),
                "s" if room.page == Page::Lobby => room.act(Zone::Settings),
                "r" if room.page == Page::Lobby => room.act(Zone::Random),
                "x" if matches!(
                    room.page,
                    Page::Chooser(MatchField::Layout | MatchField::Rule)
                ) =>
                {
                    room.act(Zone::ToggleExtras)
                }
                "f" if matches!(room.page, Page::Chooser(_)) => room.act(Zone::Favourite),
                "m" if matches!(room.page, Page::Lobby | Page::More | Page::Map) => {
                    room.act(Zone::Diagram)
                }
                _ => return,
            },
        }
        self.carry_out();
    }

    /// The match that [`Outcome::Launch`] asked for is over. Gives who held which controller at its end, in player
    /// order: the lobby has to give each player their own again.
    pub fn returned(&mut self, exit_code: i32, now: f64) -> Vec<Holder> {
        self.now = now;
        let left = self.places.take_left().unwrap_or_default();
        let (films, creations) = (self.places.films(ENGINES), self.places.creations());
        let progress = self.places.progress();
        // What the players changed in the match is in the file by now. Ours is older, and would undo it.
        let (memory, _) = self.places.recall();
        let room = self.front.room_mut();
        room.now = now;
        (room.films, room.progress) = (films, progress);
        (room.in_game, room.show_menu, room.stopping) = (false, false, false);
        room.busy_text.clear();
        if memory.selection.is_some() {
            let o = &mut room.plan.options;
            (o.pads, o.volume) = (memory.options.pads, memory.options.volume);
            o.normalize();
        }
        room.plan.reload_creations(creations, None);
        room.open(ScreenPage::Lobby);
        room.focus = Zone::Play;
        room.played = exit_code == 0;
        room.party.handoff(now);
        if let Some(words) = stop_words(exit_code) {
            room.flash(words, 8.);
        } else if left.completed && room.plan.next_mission() {
            room.played = false;
            let words = format!("Mission complete. Next: {}.", next_name(room));
            room.flash(words, 8.);
            keep(room, &self.places, self.set_up);
        }
        self.name_seats(&left);
        self.carry_out();
        left.seats
    }
    /// Somebody may have gone on with another controller during the match.
    fn name_seats(&mut self, left: &Ended) {
        let seats = &mut self.front.room_mut().party.seats;
        for (seat, holder) in seats.iter_mut().zip(&left.seats) {
            let d = &mut seat.device;
            if d.name != holder.name {
                d.kind = None;
            }
            d.name.clone_from(&holder.name);
            (d.twin, d.ids) = (holder.twin, holder.ids.clone());
        }
    }
    /// The same match once more, as the players left it: with their controllers, and with what they changed in its menu.
    pub fn again(&mut self, request: &LaunchRequest) -> LaunchRequest {
        let left = self.places.take_left().unwrap_or_default();
        let (memory, _) = self.places.recall();
        let mut request = request.clone();
        // From the beginning, also when it had gone on from a checkpoint.
        request.resume = None;
        if memory.selection.is_some() {
            let mut o = memory.options;
            o.normalize();
            request.volume = (o.volume > 0).then_some(o.volume as u8);
            for (player, style) in request.players.iter_mut().zip(o.pads) {
                player.style = style;
            }
        }
        for (player, holder) in request.players.iter_mut().zip(&left.seats) {
            player.name.clone_from(&holder.name);
            (player.twin, player.ids) = (holder.twin, holder.ids.clone());
        }
        self.name_seats(&left);
        request
    }
    /// The screen is another one than when this request was made.
    pub fn fit(&self, request: &mut LaunchRequest) {
        let options = &self.front.room().plan.options;
        request.picture = crate::launch::picture(options, self.screen);
    }
    /// The match did not even start.
    pub fn not_started(&mut self, words: &str, now: f64) {
        self.returned(0, now);
        let room = self.front.room_mut();
        room.played = false;
        room.flash(format!("The match could not start. {words}"), 10.);
        self.carry_out();
    }

    fn carry_out(&mut self) {
        let room = self.front.room_mut();
        for command in std::mem::take(&mut room.commands) {
            self.changed = true;
            match command {
                Command::Launch | Command::Continue | Command::Watch(_) => {
                    let (places, screen) = (&self.places, self.screen);
                    let request = match command {
                        Command::Watch(i) => room.film_request(i, places, screen),
                        Command::Continue => room.continue_request(places, screen),
                        _ => room.request(places, screen),
                    };
                    match request {
                        Ok(request) => {
                            if request.film.is_none() {
                                room.plan.note_played()
                            }
                            room.notice_until = 0.;
                            room.party.handoff(room.now);
                            keep(room, places, self.set_up);
                            self.outcomes.push(Outcome::Launch(Box::new(request)));
                        }
                        Err(words) => room.flash(words, 6.),
                    }
                }
                Command::Erase(i) => {
                    room.party.remove(i, room.now);
                    room.sync_party_size();
                }
                Command::Save => keep(room, &self.places, self.set_up),
                Command::SetUp => {
                    self.set_up = true;
                    keep(room, &self.places, true)
                }
                Command::Controllers(effect) => self.outcomes.push(Outcome::Controllers(effect)),
                Command::Reorder(on) => self.outcomes.push(Outcome::Reorder(on)),
                Command::Quit => self.outcomes.push(Outcome::Quit),
                // These belong to the menu inside a match, which the match's host runs.
                Command::Leave
                | Command::Restart
                | Command::Resume
                | Command::Volume(_)
                | Command::SaveMap
                | Command::Refresh => {}
            }
        }
        // Carrying a command out can ask for another redraw.
        room.commands.clear();
    }
}

fn next_name(room: &Room) -> String {
    room.plan.value(room.plan.map_field())
}

fn keep(room: &mut Room, places: &Places, set_up: bool) {
    if let Err(words) = places.remember(&room.plan, set_up) {
        room.flash(format!("The settings were not saved. {words}"), 6.);
    }
}
