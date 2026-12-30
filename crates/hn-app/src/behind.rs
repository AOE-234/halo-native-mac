//! The lobby behind another app. Whoever has only a controller could never bring it back: macOS gives a controller's buttons
//! to the app in front. So after a moment the lobby listens too, but only for one thing: the menu button, held. Everything
//! else may be meant for what is in front. And over what may be another game it does not come at all ([`Who`]).
use crate::others::Who;
use hn_menu::{Control, Desk, Device};

/// A notice that comes and goes is no reason to do anything.
const AWAY: f64 = 1.;
/// So long the button is held.
const HOLD: f64 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Front,
    /// Another app is in front, and the controllers are heard.
    Behind,
    /// Somebody wants the lobby back.
    Called,
    /// macOS asks something, over the page that said so. The page stays usable.
    Asked,
    /// Something that may be a game is in front. Nothing is heard.
    Elsewhere,
}

/// Another app is in front of the lobby, since when, and who wants it back.
#[derive(Debug, Default)]
pub struct Covered {
    since: Option<f64>,
    /// Which places hold the button, and since when. `None`: it was down before it could mean this.
    held: Vec<(usize, Option<f64>)>,
    heard: bool,
    /// Since when the lobby is on its way back.
    called: Option<f64>,
}
/// Coming to the front takes macOS a moment. After this long it has not worked.
const COMING: f64 = 5.;

impl Covered {
    pub fn look(&mut self, who: Who, there: &[Device], now: f64) -> Place {
        if who == Who::PerhapsGame {
            *self = Self::default();
            return Place::Elsewhere;
        }
        let in_front = matches!(who, Who::Us | Who::Question);
        let holds = |d: &&Device| d.pad.buttons & Control::START != 0;
        // The same press must not start a match, so nothing counts until the button is up.
        if let Some(since) = self.called {
            let held = there.iter().any(|d| holds(&d));
            if held && in_front || !in_front && now - since < COMING {
                return Place::Behind;
            }
            self.called = None;
        }
        if in_front {
            *self = Self::default();
            return match who {
                Who::Question => Place::Asked,
                _ => Place::Front,
            };
        }
        if now - *self.since.get_or_insert(now) < AWAY {
            return Place::Front;
        }
        let first = !std::mem::replace(&mut self.heard, true);
        let before = std::mem::take(&mut self.held);
        for d in there.iter().filter(holds) {
            let since = before.iter().find(|(place, _)| *place == d.place);
            let since = since.map_or((!first).then_some(now), |(_, since)| *since);
            self.held.push((d.place, since));
        }
        let mut long = self.held.iter().filter_map(|(_, since)| *since);
        if long.any(|since| now - since >= HOLD) {
            *self = Self::default();
            self.called = Some(now);
            return Place::Called;
        }
        Place::Behind
    }
}
/// What the page gets from the controllers.
#[derive(Debug, Default)]
pub struct Hands {
    /// The presses are for the page.
    on: bool,
    /// The previous report while another app owned the controllers. It is used
    /// only to distinguish held controls from a new edge on the return tick.
    previous: Vec<Device>,
}
impl Hands {
    /// Tells the page what is in front of it, and gives the controllers as it may have them. For every turn, before
    /// [`Desk::pads`].
    pub fn look(
        &mut self,
        desk: &mut Desk,
        who: Who,
        place: Place,
        dark: bool,
        there: &[Device],
    ) -> Vec<Device> {
        // On a dark screen nobody can read the name of a controller that is about to be paired.
        desk.permission_panel(who == Who::Question && !dark);
        desk.set_in_front(who == Who::Us && !dark);
        // The press that calls the lobby is no press on the page.
        desk.set_away(matches!(place, Place::Behind | Place::Called));
        if place == Place::Elsewhere {
            desk.reacquire();
        }
        let on = matches!(place, Place::Front | Place::Asked);
        if !std::mem::replace(&mut self.on, on) && on {
            desk.hands_on(&self.previous);
            self.previous.clear();
        }
        match on {
            true => there.to_vec(),
            false => {
                self.previous.clear();
                self.previous.extend_from_slice(there);
                hands_off(there)
            }
        }
    }
}
/// The same controllers with nobody's hands on them, for a page that is behind another app.
pub fn hands_off(there: &[Device]) -> Vec<Device> {
    let mut there = there.to_vec();
    there.iter_mut().for_each(|d| d.pad = Default::default());
    there
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads(buttons: u16) -> Vec<Device> {
        let mut d = Device::default();
        d.pad.buttons = buttons;
        vec![d]
    }
    /// What it says after so many seconds with these buttons down, in turn.
    fn after(covered: &mut Covered, now: &mut f64, buttons: u16, seconds: f64) -> Vec<Place> {
        let end = *now + seconds;
        let mut all = vec![];
        while *now < end {
            *now += 0.05;
            all.push(covered.look(Who::App, &pads(buttons), *now));
        }
        all
    }

    #[test]
    fn only_a_held_menu_button_brings_the_lobby_back() {
        let (mut b, mut now) = (Covered::default(), 0.);
        assert!(
            after(&mut b, &mut now, 0, 0.9)
                .iter()
                .all(|p| *p == Place::Front)
        );
        assert_eq!(after(&mut b, &mut now, 0, 0.5).pop(), Some(Place::Behind));
        // Somebody plays another game: every other button, for long, and the menu button for a moment.
        for (buttons, seconds) in [(!Control::START, 60.), (Control::START, 1.5), (0, 1.)] {
            let all = after(&mut b, &mut now, buttons, seconds);
            assert!(all.iter().all(|p| *p == Place::Behind), "{buttons:#x}");
        }
        assert!(after(&mut b, &mut now, Control::START, 2.2).contains(&Place::Called));
        // It is still down when the lobby is there. That is no press on the page: it would start a match.
        for late in [0.1, 0.5, 9.] {
            let at = now + late;
            assert_eq!(b.look(Who::Us, &pads(Control::START), at), Place::Behind);
        }
        assert_eq!(b.look(Who::Us, &pads(0), now + 9.1), Place::Front);
        // From then on it is an ordinary button again.
        assert_eq!(
            b.look(Who::Us, &pads(Control::START), now + 9.2),
            Place::Front
        );
    }

    /// It may be down while the other app comes to the front.
    #[test]
    fn a_button_that_was_down_already_does_not_count() {
        let (mut b, mut now) = (Covered::default(), 0.);
        let all = after(&mut b, &mut now, Control::START, 30.);
        assert!(!all.contains(&Place::Called));
        after(&mut b, &mut now, 0, 0.2);
        assert!(after(&mut b, &mut now, Control::START, 2.2).contains(&Place::Called));
    }

    /// Smash or Minecraft is in front, and somebody holds its menu button for long.
    #[test]
    fn never_over_what_may_be_a_game() {
        let mut b = Covered::default();
        for tenth in 0..600 {
            let place = b.look(
                Who::PerhapsGame,
                &pads(Control::START),
                f64::from(tenth) / 10.,
            );
            assert_eq!(place, Place::Elsewhere);
        }
        // They go to the Mac's desktop with the button still down.
        let mut now = 60.;
        assert!(!after(&mut b, &mut now, Control::START, 30.).contains(&Place::Called));
    }

    /// A lobby with one player in it, from the player's own list of games, and a private folder that is gone afterwards.
    struct Lobby {
        desk: Desk,
        covered: Covered,
        hands: Hands,
        now: f64,
        /// The buttons that the page got in the last turn.
        given: u16,
        dark: bool,
        folder: std::path::PathBuf,
    }
    impl Lobby {
        fn new(name: &str) -> Self {
            Self::of(name, false)
        }
        /// `looks`: it looks for controllers, as for a player. A run for a check never does.
        fn of(name: &str, looks: bool) -> Self {
            use hn_menu::{CollectionData, Places, Report, Screen};
            let halo = std::env::var_os("HN_HALO_FOLDER").map_or_else(
                || {
                    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
                    home.join("Desktop/Projects/Halo")
                },
                Into::into,
            );
            let folder = format!("hn-behind-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            let folder = folder.canonicalize().unwrap();
            let games = halo.join("Library/Halo The Master Chief Collection");
            let places = Places::open(&folder.join("private"), &games).unwrap();
            let data = CollectionData::load(halo.join("work/build/Content.json")).unwrap();
            let screen = Screen {
                width: 3840,
                height: 2160,
                hz: 120,
            };
            let mut desk = Desk::new(data, places, screen, 0.);
            desk.line(&Report::WarmUp.to_line(), 0.).unwrap();
            desk.line(&Report::Ready.to_line(), 0.).unwrap();
            if !looks {
                desk.never_ask();
            }
            let room = desk.front.menu().unwrap();
            room.open(hn_menu::ScreenPage::Lobby);
            let mut this = Self {
                desk,
                covered: Covered::default(),
                hands: Hands::default(),
                now: 0.,
                given: 0,
                dark: false,
                folder,
            };
            for buttons in [0, Control::SOUTH, 0] {
                this.wait(Who::Us, buttons, 1.);
            }
            let room = this.desk.front.room();
            assert_eq!(room.party.seats.len(), 1);
            this.desk.take_outcomes();
            this
        }
        /// One turn of the real lobby, but for its window. A press that calls it never reaches the page.
        fn step(&mut self, who: Who, buttons: u16) -> Place {
            self.now += 0.05;
            let there = pads(buttons);
            let place = self.covered.look(who, &there, self.now);
            let there = self
                .hands
                .look(&mut self.desk, who, place, self.dark, &there);
            self.given = there[0].pad.buttons;
            self.desk.pads(&there, self.now);
            self.desk
                .controllers(vec![], hn_input::pairing::Bluetooth::On);
            place
        }
        fn wait(&mut self, who: Who, buttons: u16, seconds: f64) {
            let end = self.now + seconds;
            while self.now < end {
                self.step(who, buttons);
            }
        }
        fn started(&mut self) -> bool {
            let all = self.desk.take_outcomes();
            let launch = |o: &hn_menu::Outcome| matches!(o, hn_menu::Outcome::Launch(_));
            all.iter().any(launch) || self.desk.front.room().stopping
        }
    }
    impl Drop for Lobby {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    /// In the lobby that same button is Play.
    #[test]
    fn the_press_that_calls_the_lobby_starts_nothing() {
        let mut l = Lobby::new("called");
        l.wait(Who::App, 0, 3.);
        let mut tries = 0;
        while l.step(Who::App, Control::START) != Place::Called {
            tries += 1;
            assert!(tries < 100, "it is never called");
        }
        assert!(!l.started() && l.given == 0, "in the turn itself");
        // macOS takes a moment, and asks something on top of it all.
        for (who, seconds) in [(Who::App, 0.3), (Who::Us, 5.), (Who::Question, 5.)] {
            l.wait(who, Control::START, seconds);
            assert_eq!(l.given, 0, "{who:?}");
        }
        l.wait(Who::Us, 0, 2.);
        assert!(!l.started(), "and not when it is let go of");
        // From then on it is Play again.
        l.wait(Who::Us, Control::START, 0.2);
        l.wait(Who::Us, 0, 1.);
        assert!(l.started());
    }

    #[test]
    fn the_page_is_told_when_it_cannot_be_seen() {
        use hn_input::pairing::Effect;
        use hn_menu::{Outcome, Zone};
        // The lobby itself looks for them while it is in front, so the guide asks for nothing again.
        let mut l = Lobby::of("unseen", true);
        assert!(l.desk.front.room().discovery().is_some());
        l.desk.press(Zone::Connect);
        l.wait(Who::Us, 0, 2.);
        // Whether it looks at all. What it looks for is said beside it.
        let told = |l: &mut Lobby| {
            let mut all = l.desk.take_outcomes();
            all.retain(|o| {
                matches!(
                    o,
                    Outcome::Controllers(Effect::Listen | Effect::StopLooking)
                )
            });
            all
        };
        assert!(told(&mut l).is_empty());
        assert!(l.desk.front.room().discovery().is_some());
        for (who, dark, expected) in [
            (Who::App, false, Effect::StopLooking),
            (Who::Us, false, Effect::Listen),
            (Who::PerhapsGame, false, Effect::StopLooking),
            (Who::Us, false, Effect::Listen),
            (Who::Us, true, Effect::StopLooking),
        ] {
            l.dark = dark;
            l.wait(who, 0, 2.);
            let all = told(&mut l);
            let asked = |o: &Outcome| matches!(o, Outcome::Controllers(e) if *e == expected);
            assert!(all.len() == 1 && asked(&all[0]), "{who:?} {dark}");
            let looks = l.desk.front.room().discovery().is_some();
            assert_eq!(looks, expected == Effect::Listen, "{who:?} {dark}");
        }
    }

    /// A game is quit with a button that is still down when Halo is in front.
    #[test]
    fn what_was_held_in_another_game_starts_nothing() {
        let mut l = Lobby::new("held");
        l.wait(Who::PerhapsGame, Control::START, 60.);
        l.wait(Who::Us, Control::START, 5.);
        l.wait(Who::Us, 0, 1.);
        assert!(!l.started());
    }

    #[test]
    fn a_new_direction_on_the_first_report_after_behind_is_heard() {
        let mut l = Lobby::new("instant");
        l.wait(Who::App, 0, 3.);
        let from = l.desk.front.room().current();
        assert_eq!(l.step(Who::Us, Control::DOWN), Place::Front);
        assert_ne!(l.desk.front.room().current(), from);
        assert!(!l.started());
    }

    #[test]
    fn a_silent_reader_does_not_turn_a_held_button_into_play() {
        for after_match in [false, true] {
            for button in [Control::SOUTH, Control::START] {
                let mut l = Lobby::new(&format!("silent-{after_match}-{button}"));
                if after_match {
                    l.desk.returned(0, l.now);
                    l.desk.set_in_front(false);
                    // A slow handoff can outlast the entire button guard.
                    for _ in 0..12 {
                        l.now += 0.05;
                        l.desk.pads(&pads(0), l.now);
                    }
                } else {
                    l.wait(Who::PerhapsGame, 0, 3.);
                }
                l.wait(Who::Us, 0, 0.1);
                l.wait(Who::Us, button, 1.);
                assert!(!l.started(), "{button} was held across the return");
                l.wait(Who::Us, 0, 0.1);
                l.wait(Who::Us, button, 0.15);
                assert!(l.started(), "{button} pressed again must launch");
            }
        }
    }

    #[test]
    fn behind_another_app_nobody_presses_anything_on_the_page() {
        let off = hands_off(&pads(0xffff));
        assert!(off.len() == 1 && off[0].pad == Default::default());
    }
}
