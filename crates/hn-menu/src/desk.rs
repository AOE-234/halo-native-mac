//! What stands between a window and the menu: keys, mouse, controllers and report lines go in, and what the app has to
//! do comes out. No AppKit here, so a test drives it as the window does. After Halo Couch's `app/src/app.rs`.
use crate::{
    CollectionData, Command, Device, ENGINES, Ended, Fits, Front, HOLD, Holder, LaunchRequest,
    MatchField, MatchPlan, PadLabels, Places, Progress, Report, Room, Screen, ScreenPage, Since,
    Stage, Zone, stop_words,
};
use hn_input::{
    DeviceStatus,
    finding::Heard,
    pairing::{Bluetooth, Effect},
};
use std::sync::Arc;

mod input;
mod matches;
pub(crate) mod speech;

/// What the app has to do now. The menu has done its own part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Start this match or film.
    Launch(Box<LaunchRequest>),
    /// The guide for connecting a controller asks for this: [`hn_input::Native::carry_out`].
    Controllers(Effect),
    /// Choose the places anew, or stop doing so: [`hn_input::Hub::begin_reorder`] and `end_reorder`.
    Reorder(bool),
    /// The match that [`Desk::wait_for_last`] holds back is not wanted any more.
    StopWaiting,
    /// Start preparing again.
    TryAgain,
    /// The window was closed, or a player chose to quit.
    Quit,
}

#[derive(Debug, Default)]
enum Reception {
    #[default]
    Ready,
    Waiting,
    Settling(f64),
}

#[derive(Debug)]
pub struct Desk {
    listener: speech::Listener,
    permission_panel: bool,
    reception: Reception,
    pub front: Front,
    pub places: Places,
    /// The screen a request is made for.
    pub screen: Screen,
    now: f64,
    /// Something on the screen changed since [`Self::take_changed`].
    changed: bool,
    pub(crate) moved_focus: bool,
    outcomes: Vec<Outcome>,
    /// The page about macOS's questions was read, on this start or an earlier one.
    set_up: bool,
    /// What was changed after this is saved.
    since: Since,
    writer: Option<crate::Writer>,
    scan: Option<std::thread::JoinHandle<matches::Lists>>,
    scan_again: bool,
    focus_checkpoint: bool,
    names: crate::Names,
    /// The controllers as they were painted last.
    painted: Vec<Device>,
    /// Somebody used a controller since [`Self::take_pressed`].
    pressed: bool,
    /// When somebody last used anything, and whether "Continue" was selected later than "Play".
    touched: f64,
    goes_on: bool,
    /// The controllers before the menu is there: what each held, and whose "quit" is held since when.
    early: Vec<Device>,
    quitting: Option<(usize, f64)>,
    /// The games of this app when some of them are left out.
    all: Option<Arc<CollectionData>>,
    /// Which games are not here, to be said when the menu opens.
    left_out: Option<String>,
    /// The next match waits for the end of the last one.
    waiting: bool,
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
        let since = Since::now(&plan, set_up);
        let mut desk = Self {
            listener: Default::default(),
            permission_panel: false,
            reception: Reception::Ready,
            front: Front::new(plan, now),
            places,
            screen,
            now,
            changed: true,
            moved_focus: false,
            outcomes: Vec::new(),
            set_up,
            since,
            writer: None,
            scan: None,
            scan_again: false,
            focus_checkpoint: false,
            names: Default::default(),
            painted: Vec::new(),
            pressed: false,
            touched: now,
            goes_on: false,
            early: Vec::new(),
            quitting: None,
            all: None,
            left_out: None,
            waiting: false,
        };
        let (films, progress) = (desk.places.films(ENGINES), desk.places.progress());
        let room = desk.front.room_mut();
        (room.films, room.progress) = (films, progress);
        room.connecting.kept = desk.places.remembered();
        room.names = desk.places.names();
        desk.names.clone_from(&room.names);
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

    /// The window polls completions. Non-window callers can continue to use synchronous saves.
    pub fn background_work(&mut self) {
        self.writer = Some(crate::Writer::default());
    }
    fn flush(&mut self) {
        if let Some(w) = &mut self.writer
            && let Err(e) = w.flush(&mut self.since)
        {
            self.front
                .room_mut()
                .flash(format!("Couldn’t save settings. {e}"), 6.);
            self.changed = true;
        }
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
    /// Analog echoes and the pairing hints do not invalidate the rest of the page.
    pub fn take_card_changes(&mut self) -> bool {
        let room = self.front.room_mut();
        std::mem::take(&mut room.cards.dirty)
            && !room.in_game
            && (room.page == ScreenPage::Lobby || room.inspecting() || room.listening())
    }
    pub fn take_outcomes(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.outcomes)
    }
    /// A brief pulse per seat. Translate into current device positions after reseating.
    pub fn motors(&self) -> [bool; 4] {
        self.front.room().motor_pulses()
    }
    /// Whether a controller was used: then nobody needs to see the mouse's pointer.
    pub fn take_pressed(&mut self) -> bool {
        std::mem::take(&mut self.pressed)
    }
    /// What the next press on Play would start, or on Continue if that was selected last. Changes nothing. The number is
    /// for how long nobody has touched anything, or 0 while they are elsewhere than on the lobby's own page: somebody may
    /// be choosing.
    pub fn next_match(&mut self) -> Option<(LaunchRequest, f64)> {
        if !self.ready() || self.waiting || self.scan.is_some() {
            return None;
        }
        let room = self.front.room();
        match room.focus {
            Zone::Continue => self.goes_on = true,
            Zone::Play => self.goes_on = false,
            _ => {}
        }
        if room.in_game || room.party.missing().is_some() {
            return None;
        }
        let request = match self.goes_on && room.resumable().is_some() {
            // It would move the menu to that mission, so it is asked for with a copy.
            true => room.clone().continue_request(&self.places, self.screen),
            false => room.request(&self.places, self.screen),
        };
        let still = match room.page {
            ScreenPage::Lobby => self.now - self.touched,
            _ => 0.,
        };
        Some((request.ok()?, still))
    }
    /// Something on the page moves by itself.
    pub fn is_moving(&self) -> bool {
        match self.front.prepare.stage() {
            Stage::Ready => self.front.room().is_moving(),
            Stage::Checking | Stage::WarmingUp => true,
            // This takes minutes, and every core is busy with it. The page asks for a new picture when it changes.
            Stage::Building { .. } | Stage::Failed(_) => self.quitting.is_some(),
        }
    }
    /// How far "quit" is held while the menu is not there yet, 0 to 1.
    pub fn quit_fraction(&self) -> f64 {
        let since = self.quitting.map(|(_, since)| since);
        since.map_or(0., |since| ((self.now - since) / HOLD).clamp(0., 1.))
    }
    /// The controller whose buttons a page before the menu names.
    pub fn early_pad(&self) -> Option<&Device> {
        self.early.first()
    }
    /// Not every choice is saved when it is made, so what is left is saved now.
    pub fn quit(&mut self) {
        self.listener.cancel();
        self.flush();
        keep_last(
            self.front.room_mut(),
            &self.places,
            self.set_up,
            &mut self.since,
        );
        self.outcomes.push(Outcome::Quit)
    }

    fn carry_out(&mut self) {
        let handing_over = self.front.room().commands.iter().any(|c| {
            matches!(
                c,
                Command::Launch
                    | Command::Continue
                    | Command::Watch(_)
                    | Command::Quit
                    | Command::SetUp
                    | Command::Erase(_)
            )
        });
        if handing_over {
            self.flush();
        }
        let room = self.front.room_mut();
        for command in std::mem::take(&mut room.commands) {
            self.changed = true;
            match command {
                // The match's window would wait behind that question, without anybody's controller.
                Command::Launch | Command::Continue | Command::Watch(_)
                    if room.connecting.bluetooth == Bluetooth::Asking =>
                {
                    let words = "Click Allow for Bluetooth on Mac.";
                    room.flash(words, 8.);
                }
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
                            room.connecting.launching = true;
                            if let Some(stop) = room.connecting.stop() {
                                self.outcomes.push(Outcome::Controllers(stop));
                            }
                            room.film = request.film.is_some();
                            room.notice_until = 0.;
                            room.party.handoff(room.now);
                            keep(room, places, self.set_up, &mut self.since);
                            self.outcomes.push(Outcome::Launch(Box::new(request)));
                        }
                        Err(words) => room.flash(words, 6.),
                    }
                }
                Command::Erase(i) => {
                    room.remove(i);
                    keep(room, &self.places, self.set_up, &mut self.since)
                }
                Command::Save => {
                    if !handing_over && let Some(w) = &mut self.writer {
                        if let Err(e) =
                            w.request(&self.places, &room.plan, self.set_up, &mut self.since)
                        {
                            room.flash(format!("Couldn’t save settings. {e}"), 6.)
                        }
                    } else {
                        keep(room, &self.places, self.set_up, &mut self.since)
                    }
                }
                Command::SetUp => {
                    self.set_up = true;
                    keep(room, &self.places, true, &mut self.since)
                }
                Command::Remember => {
                    // Only the list of controllers would be shorter without it.
                    let _ = self.places.remember_controllers(&room.connecting.kept);
                }
                Command::Controllers(effect) => self.outcomes.push(Outcome::Controllers(effect)),
                Command::Reorder(on) => self.outcomes.push(Outcome::Reorder(on)),
                Command::Quit => {
                    keep_last(room, &self.places, self.set_up, &mut self.since);
                    self.outcomes.push(Outcome::Quit)
                }
                Command::Leave if self.waiting => self.outcomes.push(Outcome::StopWaiting),
                // These belong to the menu inside a match, which the match's host runs.
                Command::Leave
                | Command::Restart
                | Command::Resume
                | Command::Volume(_)
                | Command::SaveMap
                | Command::Refresh => {}
            }
        }
        if self.names != room.names {
            self.names.clone_from(&room.names);
            if let Err(e) = self.places.remember_names(&room.names) {
                room.flash(format!("Couldn’t save names. {e}"), 6.);
            }
        }
        // Carrying a command out can ask for another redraw.
        room.commands.clear();
        self.changed |= self.listener.update(room, self.permission_panel);
    }
}

fn next_name(room: &Room) -> String {
    room.plan.value(room.plan.map_field())
}

fn keep(room: &mut Room, places: &Places, set_up: bool, since: &mut Since) {
    if let Err(words) = places.remember_changes(&room.plan, set_up, since) {
        room.flash(format!("The settings were not saved. {words}"), 6.);
    }
}
/// For "quit". On the page of the first start nothing was chosen yet, and while a match runs its own menu saves.
fn keep_last(room: &mut Room, places: &Places, set_up: bool, since: &mut Since) {
    if set_up
        && !room.in_game
        && let Err(words) = places.remember_changes(&room.plan, set_up, since)
    {
        // Nobody sees the page any more.
        eprintln!("[lobby] the settings were not saved: {words}");
    }
}
