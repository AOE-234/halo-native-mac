//! What reaches the desk from outside: report lines, controllers, the window, the mouse and the keys.
use super::*;

impl Desk {
    /// One line from the process that prepares the graphics. A bad or misplaced line changes nothing.
    pub fn line(&mut self, line: &str, now: f64) -> Result<(), String> {
        self.now = now;
        let report = Report::from_line(line)?;
        self.front.prepare.take(report.clone(), now)?;
        self.changed = true;
        match report {
            Report::Without(games) => self.go_without(&games),
            Report::Ready => {
                if let Some(words) = self.left_out.take() {
                    let room = self.front.room_mut();
                    room.now = now;
                    room.flash(words, 12.);
                    room.commands.clear();
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// The menu without these games. Their last choices are kept for the day they are back.
    fn go_without(&mut self, games: &[String]) {
        let room = self.front.room_mut();
        let (without, there): (Vec<_>, Vec<_>) =
            (room.plan.data.games.iter().cloned()).partition(|game| games.contains(&game.id));
        if without.is_empty() || there.is_empty() {
            return;
        }
        let (mut memory, _) = self.places.recall();
        if let Some(chosen) = memory.selection.clone().filter(|c| games.contains(&c.game)) {
            memory.games.insert(chosen.game.clone(), chosen);
        }
        self.all = Some(room.plan.data.clone());
        let data = CollectionData {
            games: there,
            fits: room.plan.data.fits.clone(),
        };
        room.plan = MatchPlan::from_memory(data, memory, self.places.creations());
        room.commands.clear();
        let names: Vec<_> = without.iter().map(|game| &*game.name).collect();
        self.left_out = Some(format!(
            "Unavailable right now (files missing or changed): {}.",
            names.join(", ")
        ));
    }

    /// Every game is looked for again. One that is back by then is in the menu, with what was chosen in it last.
    fn bring_back(&mut self) {
        self.left_out = None;
        let Some(all) = self.all.take() else {
            return;
        };
        let room = self.front.room_mut();
        let data = CollectionData {
            games: all.games.clone(),
            // Read meanwhile, perhaps.
            fits: room.plan.data.fits.clone(),
        };
        let (memory, _) = self.places.recall();
        room.plan = MatchPlan::from_memory(data, memory, self.places.creations());
        room.commands.clear();
    }

    /// What the games refuse has been read, and goes from the lists. False while a match starts or runs, which is not
    /// touched: then ask again later.
    pub fn know(&mut self, fits: &Arc<Fits>) -> bool {
        self.flush();
        let room = self.front.room_mut();
        if room.in_game || room.stopping || room.is_starting() || !self.outcomes.is_empty() {
            return false;
        }
        let before = room.plan.saved();
        room.know(fits.clone());
        self.since.follows(&before, room.plan.saved());
        self.carry_out();
        true
    }

    /// Neither the match nor another game gives us reliable pressed edges.
    /// Start the grace period on a real foreground report, never on a placeholder.
    pub fn reacquire(&mut self) {
        self.reception = Reception::Waiting;
    }

    /// The controllers as they are now. Call it every tick, with all of them.
    pub fn pads(&mut self, devices: &[Device], now: f64) {
        self.moved_focus = false;
        if self.writer.is_some() {
            if let Some(w) = &mut self.writer
                && let Err(e) = w.poll(&mut self.since)
            {
                self.front
                    .room_mut()
                    .flash(format!("Couldn’t save settings. {e}"), 6.);
                self.changed = true;
            }
            self.finish_scan(false);
        }
        let was_showing = {
            let room = self.front.room_mut();
            now < room.notice_until
        };
        let before = std::mem::replace(&mut self.now, now);
        if !self.ready() {
            // The time that is left, and the tip.
            let building = matches!(self.front.prepare.stage(), Stage::Building { .. });
            self.changed |= building && before.floor() != now.floor();
            // The words can change by the time alone, and only the bar below them is painted again and again.
            let prepare = &self.front.prepare;
            self.changed |= prepare.detail(before) != prepare.detail(now);
            let quitting = self.quitting.is_some();
            let named = |list: &[Device]| list.first().map(|d| (d.kind(), d.place));
            let first = named(&self.early);
            self.early_pads(devices);
            // The bar goes when the button is let go of, and the page names the buttons of the first controller.
            self.changed |= quitting && self.quitting.is_none() || first != named(devices);
            return;
        }
        let room = self.front.room_mut();
        room.now = now;
        let fine = matches!(room.page, ScreenPage::Controls);
        let same = |(a, b): (&Device, &Device)| {
            if (room.page == ScreenPage::Lobby
                || room.inspecting()
                || matches!(room.page,ScreenPage::Chooser(f) if f==MatchField::Mode || room.is_grid(f)))
                && !room.in_game
            {
                a.name == b.name
                    && a.place == b.place
                    && a.twin == b.twin
                    && a.kind == b.kind
                    && a.battery == b.battery
            } else {
                a.looks_like(b, fine)
            }
        };
        let moved =
            self.painted.len() != devices.len() || !self.painted.iter().zip(devices).all(same);
        if moved {
            self.painted.clear();
            self.painted.extend_from_slice(devices);
        }
        self.reception = match self.reception {
            Reception::Ready => Reception::Ready,
            _ if !room.connecting.in_front || devices.is_empty() => Reception::Waiting,
            Reception::Waiting => Reception::Settling(now + 0.24),
            Reception::Settling(until) if now < until => Reception::Settling(until),
            Reception::Settling(_) => Reception::Ready,
        };
        let listen = matches!(self.reception, Reception::Ready);
        let joining = room.party.ready() && !room.party.settled(now - 0.25);
        let mut actions = room.party.update(
            devices,
            now,
            room.in_game,
            room.show_menu,
            listen && !room.stopping,
        );
        if self.waiting {
            // The menu of a match is not here, and there is no match yet.
            use crate::InputAction::{End, Lost, Menu};
            actions.retain(|a| !matches!(a, Menu(_) | Lost(_) | End));
        }
        self.pressed |= !actions.is_empty();
        if actions.iter().any(|event| {
            room.page != ScreenPage::Lobby
                || !matches!(
                    event,
                    crate::InputAction::North(_) | crate::InputAction::West(_)
                )
        }) {
            self.touched = now;
        }
        // A single direction on a stable grid only changes the two tiles, the
        // page count, and button hints. Structural changes use the full paint.
        let moving_focus = matches!(actions.as_slice(), [crate::InputAction::Move(_, _)])
            && !self.changed
            && !joining
            && !moved
            && !room.is_moving()
            && !was_showing
            && !room.away
            && !room.in_game
            && room.hover.is_none()
            && (matches!(
                room.page,
                ScreenPage::Lobby | ScreenPage::Chooser(MatchField::Mode)
            ) || matches!(room.page,ScreenPage::Chooser(f) if room.is_grid(f)));
        let previous = (room.page, room.plan.game_id, room.cursor / 12);
        if !actions.is_empty() {
            self.focus_checkpoint = false;
        }
        room.accept(actions);
        room.tick();
        self.moved_focus = moving_focus
            && previous == (room.page, room.plan.game_id, room.cursor / 12)
            && !room.is_moving()
            && room.notice_until <= now;
        self.changed |= moved || joining || was_showing && now >= room.notice_until;
        self.carry_out();
    }

    /// Before the menu nobody has a seat, so every controller counts: holding "back" quits, and where preparing has failed
    /// "yes" or Start tries again.
    fn early_pads(&mut self, devices: &[Device]) {
        let before = std::mem::replace(&mut self.early, devices.to_vec());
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

    /// For a run that ends by itself: nothing asks the player for anything, and no page opens because nobody is there.
    pub fn never_ask(&mut self) {
        self.front.room_mut().connecting.never_ask()
    }
    /// Another app came to the front of the menu, or it is back.
    pub fn set_away(&mut self, away: bool) {
        let now = self.now;
        let room = self.front.room_mut();
        if std::mem::replace(&mut room.away, away) != away {
            // The button that brought it back is not a press on the page.
            room.party.handoff(now);
            self.changed = true;
        }
    }
    /// Whether Halo is really in front, so that its page can be seen: only then does it look for controllers, and only then
    /// do things happen by themselves. Before [`Self::controllers`].
    pub fn set_in_front(&mut self, on: bool) {
        self.front.room_mut().connecting.in_front = on
    }
    /// The controllers belonged to something else until now. What is held down on them is no press here. Before
    /// [`Self::pads`].
    pub fn hands_on(&mut self, previous: &[Device]) {
        let party = &mut self.front.room_mut().party;
        // While in the background we saw neutral input. Restore the previous
        // report as the baseline, without turning its buttons into presses.
        for d in &mut party.latest {
            if let Some(old) = previous.iter().find(|old| old.place == d.place) {
                d.pad = old.pad;
            }
        }
        for seat in &mut party.seats {
            if let Some(old) = previous.iter().find(|old| old.place == seat.device.place) {
                seat.device.pad = old.pad;
            }
        }
        party.handoff(self.now)
    }
    /// What Bluetooth hears while the page for connecting is open: [`hn_input::Native::air`]. Before
    /// [`Self::controllers`].
    pub fn air(&mut self, heard: Heard) {
        self.front.room_mut().air(heard)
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
        self.focus_checkpoint = false;
        self.touched = self.now;
        if zone == Zone::TryAgain {
            if self.front.prepare.try_again(self.now) {
                self.changed = true;
                self.quitting = None;
                self.bring_back();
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
            if room.listening()
                && !matches!(zone, Zone::Method(_) | Zone::Caller(_) | Zone::RetryXbox)
            {
                room.open(ScreenPage::Lobby);
            }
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
        self.touched = self.now;
        if let Some(room) = self.front.menu() {
            room.move_by(0, lines);
        }
        self.carry_out();
    }

    /// A key by macOS's number, with the text it types in lower case.
    pub fn key(&mut self, key: u16, shift: bool, text: &str) {
        self.touched = self.now;
        if !self.ready() {
            // Return presses the one button there can be.
            if matches!(key, 36 | 76) {
                self.press(Zone::TryAgain);
            } else if key == 53 && matches!(self.front.prepare.stage(), Stage::Failed(_)) {
                self.quit();
            }
            return;
        }
        if self.waiting {
            // Escape. The controllers hold a button for it.
            if key == 53 {
                self.outcomes.push(Outcome::StopWaiting);
            }
            return;
        }
        let now = self.now;
        let room = self.front.room_mut();
        if room.stopping {
            return;
        }
        room.now = now;
        if room.listening() {
            room.open(ScreenPage::Lobby);
        }
        self.changed |= !std::mem::replace(&mut room.keys, true);
        use ScreenPage as Page;
        match key {
            123 => room.move_by(-1, 0),
            124 => room.move_by(1, 0),
            125 => room.move_by(0, 1),
            126 => room.move_by(0, -1),
            // A name is typed as anywhere else on the Mac.
            _ if room.page == Page::Keyboard => match key {
                36 | 76 => room.act(Zone::Key(crate::Key::Done)),
                48 => room.act(Zone::Key(crate::Key::Signs)),
                51 => room.act(Zone::Key(crate::Key::Delete)),
                53 => room.act(Zone::Key(crate::Key::Cancel)),
                _ => {
                    let letters = text.chars().flat_map(|c| {
                        let small = [c; 1].into_iter();
                        let large = c.to_uppercase();
                        (small.filter(|_| !shift)).chain(large.filter(|_| shift))
                    });
                    letters.for_each(|c| room.type_letter(c))
                }
            },
            36 | 76 => room.activate_current(),
            53 => room.back(),
            49 => room.menu(0),
            48 if room.page == Page::Controls => room.act(Zone::Tab((room.seat + 1) % 4)),
            48 if room.page == Page::Lobby => room.move_by(0, if shift { -1 } else { 1 }),
            _ => match text {
                "c" if matches!(room.page, Page::Lobby | Page::Match) => room.act(Zone::Controls),
                "p" if matches!(room.page, Page::Lobby) => room.act(Zone::Connect),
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
                _ => return,
            },
        }
        self.carry_out();
    }
}
