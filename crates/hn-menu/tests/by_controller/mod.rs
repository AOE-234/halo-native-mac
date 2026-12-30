//! Halo without a mouse and without a keyboard: one walk through every page and back for every kind of controller, and an
//! evening from the first look to the lobby. The controllers and Bluetooth are made up; nothing real is listened to.
use crate::common::{SCREEN, Scratch, data, plan};
use hn_input::{
    DeviceId, DeviceStatus, Transport,
    finding::{Caller, Heard, Pair, Spot},
    pairing::{Bluetooth, Effect, Method, Stage},
};
use hn_menu::{
    Command, Connecting, Desk, Device, Film, MatchField, MatchPlan, Outcome, PadLabels, Party,
    Report, Room, ScreenPage as P, Zone as Z,
};
use std::collections::{BTreeSet, VecDeque};

mod connecting;

type Pad = hn_input::Kind;

/// One controller of each kind that can sit on a couch.
fn kinds() -> Vec<Pad> {
    let mut all = Pad::ALL.to_vec();
    all.retain(|k| *k != Pad::KeyboardMouse);
    all
}
fn device(place: usize, kind: Pad) -> Device {
    Device {
        place,
        name: kind.name().into(),
        kind: Some(kind),
        ..Default::default()
    }
}

/// A room and the hands on its controllers. Everything goes through what a controller sends.
#[derive(Clone)]
struct Couch {
    room: Room,
    pads: Vec<Device>,
    /// Who presses.
    who: usize,
    now: f64,
}
#[derive(Clone, Copy, Debug)]
enum Push {
    Yes,
    Back,
    Menu,
    Stick(i16, i16),
}
const WAYS: [Push; 4] = [
    Push::Stick(0, -32000),
    Push::Stick(32000, 0),
    Push::Stick(0, 32000),
    Push::Stick(-32000, 0),
];

impl Couch {
    fn new(kinds: &[Pad], who: usize) -> Self {
        let mut room = Room::new(plan());
        room.party = Party::new();
        room.films = vec![Film {
            game: room.plan.game().id.clone(),
            name: "Film · test".into(),
            file: "test.film".into(),
        }];
        let pads = kinds.iter().enumerate();
        let mut couch = Self {
            room,
            pads: pads.map(|(i, k)| device(i, *k)).collect(),
            who,
            now: 0.,
        };
        couch.wait(0.1);
        for i in 0..kinds.len() {
            couch.who = i;
            couch.push(Push::Yes);
        }
        couch.who = who;
        couch.wait(1.5);
        assert_eq!(couch.room.party.seats.len(), kinds.len(), "{kinds:?} join");
        couch
    }
    fn look(&mut self, after: f64) {
        self.now += after;
        let r = &mut self.room;
        r.now = self.now;
        let (game, menu, accept) = (r.in_game, r.show_menu, !r.stopping);
        let actions = r.party.update(&self.pads, self.now, game, menu, accept);
        r.accept(actions);
        r.tick();
    }
    fn wait(&mut self, seconds: f64) {
        let end = self.now + seconds;
        while self.now < end {
            self.look(0.05)
        }
    }
    fn push(&mut self, push: Push) {
        let d = &mut self.pads[self.who];
        match push {
            Push::Yes => d.pad.buttons = d.confirm(),
            Push::Back => d.pad.buttons = d.cancel(),
            Push::Menu => d.pad.buttons = hn_menu::Control::START,
            Push::Stick(x, y) => (d.pad.left_x, d.pad.left_y) = (x, y),
        }
        self.look(0.05);
        self.pads[self.who].pad = Default::default();
        self.look(0.05);
        self.look(0.05);
    }
    /// Every line of the page that the stick reaches, each with the room as it is there.
    fn lines(&self) -> Vec<(Z, Couch)> {
        let mut found: Vec<(Z, Couch)> = vec![];
        // The shortest way first: a longer one can lead through another game, which has other lines.
        let mut next = VecDeque::from([self.clone()]);
        while let Some(at) = next.pop_front() {
            let Some(zone) = at.room.current() else {
                continue;
            };
            if found.iter().any(|(z, _)| *z == zone) {
                continue;
            }
            for way in WAYS {
                let mut there = at.clone();
                there.push(way);
                if there.room.page == self.room.page {
                    next.push_back(there);
                }
            }
            found.push((zone, at));
        }
        found
    }
    /// How often "back" has to be pressed to be in the lobby, or in the game again.
    fn way_out(&self) -> Option<usize> {
        let mut c = self.clone();
        for presses in 0..6 {
            let resumed = c.room.commands.contains(&Command::Resume);
            if c.room.page == P::Lobby || c.room.in_game && resumed {
                return Some(presses);
            }
            if c.room.inspecting() {
                let seat = c.room.seat;
                c.pads[seat].pad.buttons = c.pads[seat].cancel();
                c.wait(0.9);
                c.pads[seat].pad.buttons = 0;
                c.look(0.05);
            } else {
                c.push(Push::Back);
            }
            // Choosing the places anew ends a moment later.
            if c.room.page == P::ChangePlaces {
                c.wait(4.);
            }
        }
        None
    }
}

/// Every page has a line here, so a new one does not build before somebody has said how a controller gets to it.
fn name(page: P) -> &'static str {
    match page {
        P::Lobby => "lobby",
        P::More => "more",
        P::Chooser(MatchField::Skulls) => "skulls",
        P::Chooser(_) => "chooser",
        P::Opponents => "opponents",
        P::Settings => "settings",
        P::Keyboard => "keyboard",
        P::Controls => "controls",
        P::Match => "match menu",
        P::Films => "films",
        P::Connect => "connect",
        P::ChangePlaces => "change places",
        P::Setup => "questions of the Mac",
    }
}
/// Goes through all pages that can be reached from here, tries every line of each, and gives their names.
fn walk(start: Couch, who: &str) -> BTreeSet<&'static str> {
    let mut seen = BTreeSet::new();
    let mut been: Vec<(P, bool, bool)> = vec![];
    let mut next = vec![start];
    while let Some(mut couch) = next.pop() {
        let campaign = couch.room.plan.mode().mode == 1;
        let page = couch.room.page;
        let route = (page, campaign, couch.room.inspecting());
        if been.contains(&route) {
            continue;
        }
        been.push(route);
        seen.insert(name(page));
        assert!(couch.way_out().is_some(), "{who}: no way out of {page:?}");
        if couch.room.testing() {
            couch.who = couch.room.seat;
            couch.pads[couch.who].pad.buttons = hn_menu::Control::START;
            couch.wait(1.);
            couch.pads[couch.who].pad.buttons = 0;
            couch.look(0.1);
            assert!(!couch.room.testing());
            assert!(couch.way_out().is_some());
        }
        let (all, lines) = (couch.room.actions(), couch.lines());
        // A long list goes on as it begins.
        for zone in all.iter().take(24) {
            let reached = lines.iter().any(|(z, _)| z == zone);
            assert!(reached, "{who}: {zone:?} of {page:?} cannot be reached");
        }
        for (_, mut at) in lines.into_iter().take(40) {
            at.room.commands.clear();
            at.push(Push::Yes);
            // What only a held button does is done by holding it.
            next.push(at);
        }
    }
    seen
}

const LOBBY_PAGES: [&str; 12] = [
    "change places",
    "chooser",
    "connect",
    "controls",
    "films",
    "keyboard",
    "lobby",
    "more",
    "opponents",
    "questions of the Mac",
    "settings",
    "skulls",
];

#[test]
fn every_kind_of_controller_goes_through_every_page_and_back() {
    std::thread::scope(|scope| {
        for kind in kinds() {
            scope.spawn(move || {
                let alone = Couch::new(&[kind], 0);
                let mut seen = walk(alone.clone(), kind.name());
                let mut setup = alone;
                setup.room.open(P::Setup);
                seen.extend(walk(setup, kind.name()));
                // With a friend, and as the second one.
                seen.extend(walk(Couch::new(&[Pad::Xbox, kind], 1), kind.name()));
                let seen: Vec<_> = seen.into_iter().collect();
                assert_eq!(seen, LOBBY_PAGES, "{}", kind.name());
            });
        }
    });
}

#[test]
fn players_two_to_four_do_everything_that_player_one_does() {
    let four = [Pad::Xbox, Pad::DualSense, Pad::SwitchPro, Pad::JoyCons2];
    let first = walk(Couch::new(&four, 0), "player 1");
    for who in 1..4 {
        let name = format!("player {}", who + 1);
        assert_eq!(walk(Couch::new(&four, who), &name), first);
    }
}

#[test]
fn the_menu_of_a_match_opens_and_closes_for_every_kind() {
    for kind in kinds() {
        let mut couch = Couch::new(&[Pad::Xbox, kind], 1);
        couch.room.in_game = true;
        couch.wait(0.5);
        couch.push(Push::Menu);
        assert_eq!(couch.room.page, P::Match, "{}", kind.name());
        couch.wait(1.5);
        couch.room.commands.clear();
        let seen: Vec<_> = walk(couch, kind.name()).into_iter().collect();
        assert_eq!(seen, ["controls", "match menu"]);
    }
}
