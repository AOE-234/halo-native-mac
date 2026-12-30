//! Connecting a controller, for somebody who has never connected one to a Mac: what to do for each kind, in three
//! steps, and a small state machine that a menu draws. It knows no Apple type. [`Native`](crate::Native) carries out
//! the [`Effect`]s, and [`Hub::devices`](crate::Hub::devices) says which controllers there are.
//!
use crate::words;
use crate::{
    DeviceId, DeviceStatus, Kind, PLAYERS,
    finding::{PAIRS_CLASSIC, Spot},
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    Xbox,
    PlayStation,
    SwitchPro,
    JoyCon,
    Switch2,
    Cable,
}
impl Method {
    /// The cable first: it is the one way that never fails.
    pub const ALL: [Self; 6] = [
        Self::Cable,
        Self::Xbox,
        Self::PlayStation,
        Self::SwitchPro,
        Self::JoyCon,
        Self::Switch2,
    ];
    pub fn guide(self) -> &'static Guide {
        self.guide_for(PAIRS_CLASSIC)
    }
    /// `classic`: this app pairs PlayStation and Switch 1 controllers itself.
    pub fn guide_for(self, _classic: bool) -> &'static Guide {
        &GUIDES[self as usize]
    }
    /// Whose steps to show for this kind.
    pub fn of(kind: Kind) -> Self {
        match kind {
            Kind::Xbox | Kind::Xbox360 => Self::Xbox,
            Kind::DualSense | Kind::DualShock4 => Self::PlayStation,
            Kind::SwitchPro => Self::SwitchPro,
            Kind::JoyCons | Kind::JoyConLeft | Kind::JoyConRight => Self::JoyCon,
            Kind::Switch2Pro
            | Kind::GameCube
            | Kind::JoyCons2
            | Kind::JoyCon2Left
            | Kind::JoyCon2Right => Self::Switch2,
            Kind::DualShock3 | Kind::Steam | Kind::Generic | Kind::KeyboardMouse => Self::Cable,
        }
    }
}

/// What to press on a controller that was connected before. Every evening begins with this.
pub fn wake(_kind: Kind) -> &'static str {
    "Turn it on, or plug in."
}

/// How it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Here,
    ByItself,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Two short lines under a picture.
    pub short: [&'static str; 2],
    /// The whole sentence.
    pub text: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guide {
    pub method: Method,
    pub tab: &'static str,
    pub title: &'static str,
    pub steps: [Step; 3],
    /// A name and what there is to know about it.
    pub notes: &'static [(&'static str, &'static str)],
    pub finish: Finish,
    /// All of it in one line, for the page that shows every kind.
    pub brief: &'static str,
}

const fn step(a: &'static str, b: &'static str, text: &'static str) -> Step {
    Step {
        short: [a, b],
        text,
    }
}
const WITH_A_CABLE: (&str, &str) = ("With a cable", "Plug in and press a button.");
const RETRY: (&str, &str) = ("Try again", "Turn it off and try again.");
const BOTH: (&str, &str) = ("Halo needs both Joy-Cons", "Use left and right together.");
static GUIDES: [Guide; 6] = [
    Guide {
        method: Method::Xbox,
        tab: "Xbox",
        title: "Connect an Xbox controller",
        steps: [
            step("Press Xbox", "to turn on", "Press Xbox to turn on."),
            step(
                "Hold top button",
                "until fast flash",
                "Hold top button until fast flash.",
            ),
            step("Let go", "and wait", "Let go and wait."),
        ],
        notes: &[RETRY, WITH_A_CABLE],
        finish: Finish::Here,
        brief: words::XBOX_BRIEF,
    },
    Guide {
        method: Method::PlayStation,
        tab: "PlayStation",
        title: "Connect a PlayStation controller",
        steps: [
            step(
                "Unplug it",
                "Hold PS until off",
                "Unplug it Hold PS until off.",
            ),
            step("Hold PS + Create", "to flash", "Hold PS + Create to flash."),
            step("Let go", "and wait", "Let go and wait."),
        ],
        notes: &[
            ("PS4 controller", "Hold PS + Share instead."),
            WITH_A_CABLE,
            RETRY,
        ],
        finish: Finish::Here,
        brief: "Hold PS + Create (PS4: PS + Share).",
    },
    Guide {
        method: Method::SwitchPro,
        tab: "Switch Pro",
        title: "Connect a Switch Pro",
        steps: [
            step("Allow Bluetooth", "if asked", "Allow Bluetooth if asked."),
            step(
                "Hold top button",
                "until lights flash",
                "Hold top button until lights flash.",
            ),
            step("Let go", "and wait", "Let go and wait."),
        ],
        notes: &[WITH_A_CABLE, RETRY],
        finish: Finish::Here,
        brief: "Hold top button until lights flash.",
    },
    Guide {
        method: Method::JoyCon,
        tab: "Joy-Con",
        title: "Connect a Joy-Con",
        steps: [
            step("Allow Bluetooth", "if asked", "Allow Bluetooth if asked."),
            step(
                "Hold side button",
                "until lights flash",
                "Hold side button until lights flash.",
            ),
            step("Let go", "and wait", "Let go and wait."),
        ],
        notes: &[BOTH, RETRY],
        finish: Finish::Here,
        brief: "Hold side button until lights flash.",
    },
    Guide {
        method: Method::Switch2,
        tab: "Switch 2",
        title: "Connect a Switch 2 controller",
        steps: [
            step("Allow Bluetooth", "if asked", "Allow Bluetooth if asked."),
            step(
                "Hold round button",
                "until lights move",
                "Hold round button until lights move.",
            ),
            step("Let go", "and wait", "Let go and wait."),
        ],
        notes: &[BOTH, WITH_A_CABLE, RETRY],
        finish: Finish::Here,
        brief: "Hold round button until lights move.",
    },
    Guide {
        method: Method::Cable,
        tab: "Cable",
        title: "Connect with a cable",
        steps: [
            step("Plug it in", "to your Mac", "Plug it in to your Mac."),
            step("Wait a moment", "", "Wait a moment."),
            step("Press a button", "to join", "Press a button to join."),
        ],
        notes: &[RETRY],
        finish: Finish::ByItself,
        brief: "Plug in and press a button.",
    },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bluetooth {
    #[default]
    Unknown,
    /// macOS will ask, or is asking, the player.
    Asking,
    On,
    Off,
    /// Switched off for this app in System Settings, Privacy & Security.
    Denied,
    /// This program was not packed as an app that may ask. macOS would end it if it tried.
    NotPossible,
}

/// Something for [`Native::carry_out`](crate::Native::carry_out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Uses Bluetooth from this app, so macOS asks the player the first time. New Switch 2 controllers are heard from here
    /// on, but not taken.
    Listen,
    /// Search for all others too: [`finding`](crate::finding) decides.
    Search,
    StopSearch,
    /// Only what [`Finder`](crate::finding::Finder) gives. Whoever carries it out looks once more whether it may.
    Pair(Spot),
    /// Call the one that was paired this moment and has not come. Never any other.
    Call,
    /// End a pairing that has not worked. One that has is left alone.
    GiveUp,
    /// Ends all of the above.
    StopLooking,
    /// One bounded GameController discovery attempt, never a claim of success.
    Wireless(bool),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Closed,
    /// Which kind is it?
    Choose,
    /// The three steps are on the screen. `late`: nothing has come for a while; show [`Pairing::hint`].
    Connect { method: Method, late: bool },
    /// It is there. "Press any button."
    Found { id: DeviceId, kind: Kind },
    /// It was pressed. Shown for a moment, then the guide goes on for the next controller.
    Joined {
        id: DeviceId,
        kind: Kind,
        player: usize,
    },
    /// It is there and was pressed, but four others play.
    Full { id: DeviceId, kind: Kind },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Open,
    Choose(Method),
    /// Another page, round and round: +1 or -1.
    Turn(isize),
    Back,
    Close,
}

/// Nothing came for this long: say what usually helps.
const LATE: Duration = Duration::from_secs(45);
/// "Player 2 is in" stays this long.
const WELCOME: Duration = Duration::from_millis(2500);

/// The guide, from opened to closed.
#[derive(Clone, Debug)]
pub struct Pairing {
    /// [`PAIRS_CLASSIC`]. The tests go through both.
    classic: bool,
    stage: Stage,
    since: Duration,
    method: Option<Method>,
    /// Every controller that is no newcomer any more, and what it was then.
    met: Vec<(DeviceId, Kind)>,
}

impl Default for Pairing {
    fn default() -> Self {
        Self::new(PAIRS_CLASSIC)
    }
}

impl Pairing {
    pub fn new(classic: bool) -> Self {
        Self {
            classic,
            stage: Stage::Closed,
            since: Duration::ZERO,
            method: None,
            met: vec![],
        }
    }
    pub fn guide_of(&self, method: Method) -> &'static Guide {
        method.guide_for(self.classic)
    }
    pub fn stage(&self) -> &Stage {
        &self.stage
    }
    pub fn is_open(&self) -> bool {
        self.stage != Stage::Closed
    }
    /// The words for the page that is open.
    pub fn guide(&self) -> Option<&'static Guide> {
        match &self.stage {
            Stage::Connect { method, .. } => Some(self.guide_of(*method)),
            _ => None,
        }
    }

    /// `now` is any clock that only goes forward. Give the same one to [`update`](Self::update).
    pub fn event(&mut self, event: Event, now: Duration, devices: &[DeviceStatus]) -> Vec<Effect> {
        match event {
            Event::Open if !self.is_open() => {
                self.met = devices.iter().map(|d| (d.id, d.kind)).collect();
                self.go(Stage::Choose, now)
            }
            Event::Choose(method) if self.is_open() => self.connect(method, now),
            Event::Turn(by) => match self.stage {
                Stage::Connect { method, .. } => {
                    let n = Method::ALL.len() as isize;
                    let at = Method::ALL.iter().position(|m| *m == method).unwrap_or(0) as isize;
                    self.connect(Method::ALL[(at + by).rem_euclid(n) as usize], now)
                }
                _ => vec![],
            },
            Event::Back => match self.stage {
                Stage::Closed => vec![],
                Stage::Choose => self.go(Stage::Closed, now),
                _ => self.go(Stage::Choose, now),
            },
            Event::Close if self.is_open() => self.go(Stage::Closed, now),
            _ => vec![],
        }
    }
    fn connect(&mut self, method: Method, now: Duration) -> Vec<Effect> {
        self.method = Some(method);
        self.go(
            Stage::Connect {
                method,
                late: false,
            },
            now,
        )
    }

    /// The page listens from the moment it opens until it is closed, whatever it shows.
    fn go(&mut self, stage: Stage, now: Duration) -> Vec<Effect> {
        let effects = match (self.is_open(), stage != Stage::Closed) {
            (false, true) => vec![Effect::Listen],
            (true, false) => {
                self.met.clear();
                vec![Effect::StopLooking]
            }
            _ => vec![],
        };
        (self.stage, self.since) = (stage, now);
        effects
    }

    /// Call it a few times a second, and whenever a controller came or went.
    pub fn update(&mut self, now: Duration, devices: &[DeviceStatus]) -> Vec<Effect> {
        if !self.is_open() {
            return vec![];
        }
        let fresh = devices.iter().rfind(|d| {
            let before = self.met.iter().find(|(id, _)| *id == d.id);
            before.is_none_or(|(_, kind)| kind.is_sideways() && !d.kind.is_sideways())
        });
        self.met.clear();
        self.met.extend(devices.iter().map(|d| (d.id, d.kind)));
        if let Some(d) = fresh {
            // A half that joins its pair keeps the first one's number. It is worth a word too.
            return self.go(
                Stage::Found {
                    id: d.id,
                    kind: d.kind,
                },
                now,
            );
        }
        let waited = now.saturating_sub(self.since);
        match self.stage.clone() {
            Stage::Connect { method, late } => {
                if !late && waited >= LATE {
                    self.stage = Stage::Connect { method, late: true };
                }
                vec![]
            }
            Stage::Found { id, .. } => match devices.iter().find(|d| d.id == id) {
                None => self.resume(now),
                Some(d) if d.presses == 0 => vec![],
                Some(d) => {
                    let (id, kind) = (d.id, d.kind);
                    let stage = match d.player {
                        Some(player) => Stage::Joined { id, kind, player },
                        None => Stage::Full { id, kind },
                    };
                    self.go(stage, now)
                }
            },
            Stage::Full { id, .. } => match devices.iter().find(|d| d.id == id) {
                None => self.resume(now),
                Some(&DeviceStatus {
                    kind,
                    player: Some(player),
                    ..
                }) => self.go(Stage::Joined { id, kind, player }, now),
                Some(_) => vec![],
            },
            Stage::Joined { id, .. } if waited >= WELCOME || devices.iter().all(|d| d.id != id) => {
                self.resume(now)
            }
            _ => vec![],
        }
    }
    /// Back to the steps, for the next controller.
    fn resume(&mut self, now: Duration) -> Vec<Effect> {
        match self.method {
            Some(method) => self.connect(method, now),
            None => self.go(Stage::Choose, now),
        }
    }

    pub fn hint(&self, bluetooth: Bluetooth) -> Option<&'static str> {
        let Stage::Connect { method, late } = self.stage else {
            return None;
        };
        if method != Method::Cable {
            match bluetooth {
                Bluetooth::Asking => {
                    return Some("Click Allow for Bluetooth on Mac.");
                }
                Bluetooth::Off | Bluetooth::Denied | Bluetooth::NotPossible
                    if method == Method::JoyCon =>
                {
                    return Some(words::BT_HALF);
                }
                Bluetooth::Off => return Some(words::BT_OFF),
                Bluetooth::Denied | Bluetooth::NotPossible => return Some(words::BT_DENIED),
                _ => {}
            }
        }
        late.then_some(match method {
            Method::Cable => "Try another cable or USB port.",
            Method::JoyCon => words::HALF_RETRY,
            Method::Switch2 => "Couldn’t connect · Turn it off or plug in",
            _ => words::CABLE,
        })
    }
}

/// "3 players ready", for the top of a guide or a lobby.
pub fn headline(devices: &[DeviceStatus]) -> String {
    let playing = devices.iter().filter(|d| d.player.is_some()).count();
    let waiting = devices.len() - playing;
    let s = |n| if n == 1 { "" } else { "s" };
    match (playing, waiting) {
        (0, 0) => "No controllers yet".into(),
        (0, n) => format!("{n} controller{} ready", s(n)),
        (PLAYERS, _) => format!("{PLAYERS} players ready (full)"),
        (n, 0) => format!("{n} player{} ready", s(n)),
        (n, m) => format!("{n} ready, {m} waiting"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
    fn device(n: u64, kind: Kind, player: Option<usize>, presses: u32, held: bool) -> DeviceStatus {
        DeviceStatus {
            id: DeviceId::made_up(n),
            name: kind.name().into(),
            kind,
            player,
            presses,
            held,
            ..DeviceStatus::made_up()
        }
    }

    #[test]
    fn every_kind_has_a_guide_of_its_own() {
        for (method, classic) in Method::ALL
            .into_iter()
            .flat_map(|m| [(m, false), (m, true)])
        {
            let guide = method.guide_for(classic);
            assert_eq!(guide.method, method);
            for step in guide.steps {
                assert!(!step.short[0].is_empty() && step.text.ends_with('.'));
            }
            assert!(!guide.notes.is_empty());
            assert!(
                guide
                    .steps
                    .iter()
                    .all(|s| !s.text.to_lowercase().contains("settings"))
            );
            // The player's controllers are never to be forgotten anywhere, and no page asks for that.
            let said = guide.steps.iter().map(|s| s.text);
            let said = said.chain(guide.notes.iter().map(|n| n.1));
            assert!(said.chain([guide.brief]).all(|t| !t.contains("forget")));
        }
        // The one way that always works is offered first, and nobody is sent to play with half a pair.
        assert_eq!(Method::ALL[0], Method::Cable);
        for joy_cons in [Method::JoyCon, Method::Switch2] {
            assert_eq!(joy_cons.guide().notes[0].0, "Halo needs both Joy-Cons");
        }
    }

    #[test]
    fn from_opening_the_guide_to_player_two() {
        let mut p = Pairing::default();
        let old = device(1, Kind::Xbox, Some(0), 7, true);
        assert_eq!(p.event(Event::Choose(Method::Xbox), at(0), &[]), []);
        // The page listens as soon as it is there.
        assert_eq!(
            p.event(Event::Open, at(0), std::slice::from_ref(&old)),
            [Effect::Listen]
        );
        assert_eq!(*p.stage(), Stage::Choose);
        // The one who opened it is no newcomer: their buttons work.
        p.update(at(5), std::slice::from_ref(&old));
        assert_eq!(*p.stage(), Stage::Choose);
        assert_eq!(p.event(Event::Choose(Method::JoyCon), at(10), &[]), []);
        assert_eq!(p.guide().unwrap().tab, "Joy-Con");
        // Turning the page neither ends nor starts anything.
        assert_eq!(p.event(Event::Turn(1), at(30), &[]), []);
        let mut new = device(2, Kind::Switch2Pro, None, 0, false);
        assert!(p.update(at(1000), &[old.clone(), new.clone()]).is_empty());
        assert_eq!(
            *p.stage(),
            Stage::Found {
                id: new.id,
                kind: new.kind
            }
        );
        // Its first press says hello.
        (new.player, new.presses, new.held) = (Some(1), 1, true);
        p.update(at(2000), &[old.clone(), new.clone()]);
        assert_eq!(
            *p.stage(),
            Stage::Joined {
                id: new.id,
                kind: new.kind,
                player: 1
            }
        );
        // Then the same page again, for the next friend.
        assert_eq!(p.update(at(4600), &[old.clone(), new]), []);
        assert_eq!(p.guide().unwrap().method, Method::Switch2);
        assert_eq!(p.event(Event::Close, at(5000), &[]), [Effect::StopLooking]);
        assert!(!p.is_open() && p.update(at(6000), &[old]).is_empty());
    }

    /// Halo needs both, so everybody who connects a new pair goes through this.
    #[test]
    fn the_second_joy_con_is_found_too() {
        for (first, pair, method) in [
            (Kind::JoyConLeft, Kind::JoyCons, Method::JoyCon),
            (Kind::JoyCon2Right, Kind::JoyCons2, Method::Switch2),
        ] {
            let mut p = Pairing::default();
            p.event(Event::Open, at(0), &[]);
            p.event(Event::Choose(method), at(0), &[]);
            let mut one = device(1, first, None, 0, false);
            p.update(at(1000), std::slice::from_ref(&one));
            (one.player, one.presses) = (Some(0), 1);
            for time in [2000, 5000, 40_000] {
                p.update(at(time), std::slice::from_ref(&one));
            }
            assert!(matches!(p.stage(), Stage::Connect { .. }));
            // The other half joins it, under the same number.
            one.kind = pair;
            let (id, kind) = (one.id, pair);
            p.update(at(41_000), std::slice::from_ref(&one));
            assert_eq!(*p.stage(), Stage::Found { id, kind });
            p.update(at(41_100), std::slice::from_ref(&one));
            let joined = Stage::Joined {
                id,
                kind,
                player: 0,
            };
            assert_eq!(*p.stage(), joined);
            // Back at the steps, the wait begins anew. "Still nothing?" would have them forget what works.
            p.update(at(44_000), std::slice::from_ref(&one));
            p.update(at(60_000), std::slice::from_ref(&one));
            assert_eq!(p.hint(Bluetooth::On), None);
            // A pair that is split again is nothing new.
            one.kind = first;
            p.update(at(61_000), std::slice::from_ref(&one));
            assert!(matches!(p.stage(), Stage::Connect { .. }));
        }
    }

    #[test]
    fn a_controller_that_goes_again_a_fifth_one_and_a_long_wait() {
        let mut p = Pairing::default();
        p.event(Event::Open, at(0), &[]);
        p.event(Event::Choose(Method::Cable), at(0), &[]);
        assert_eq!(p.hint(Bluetooth::Unknown), None);
        p.update(LATE, &[]);
        assert!(
            p.hint(Bluetooth::Unknown)
                .unwrap()
                .contains("another cable")
        );
        let fifth = device(5, Kind::Generic, None, 1, false);
        p.update(LATE, std::slice::from_ref(&fifth));
        p.update(LATE, std::slice::from_ref(&fifth));
        assert!(matches!(p.stage(), Stage::Full { .. }));
        p.update(LATE, &[]);
        assert_eq!(
            *p.stage(),
            Stage::Connect {
                method: Method::Cable,
                late: false
            }
        );
        p.event(Event::Back, LATE, &[]);
        assert_eq!(*p.stage(), Stage::Choose);
        p.event(Event::Back, LATE, &[]);
        assert!(!p.is_open());
    }

    /// No page waits for something that cannot come.
    #[test]
    fn every_page_ends_in_a_way_that_is_open() {
        for method in Method::ALL {
            let mut p = Pairing::default();
            p.event(Event::Open, at(0), &[]);
            p.event(Event::Choose(method), at(0), &[]);
            assert!(p.hint(Bluetooth::On).is_none());
            if method != Method::Cable {
                assert!(p.hint(Bluetooth::Asking).unwrap().contains("Allow"));
                for state in [Bluetooth::Off, Bluetooth::Denied, Bluetooth::NotPossible] {
                    let line = p.hint(state).unwrap();
                    assert!(!line.to_lowercase().contains("settings"));
                    assert!(matches!(
                        line,
                        words::BT_DENIED | words::BT_HALF | words::BT_OFF
                    ));
                }
            } else {
                assert!(p.hint(Bluetooth::Denied).is_none());
            }
            p.update(LATE, &[]);
            let hint = p.hint(Bluetooth::On).unwrap();
            assert!(!hint.is_empty() && !hint.contains("forget"));
            assert_eq!(
                hint,
                match method {
                    Method::Cable => "Try another cable or USB port.",
                    Method::JoyCon => words::HALF_RETRY,
                    Method::Switch2 => "Couldn’t connect · Turn it off or plug in",
                    _ => words::CABLE,
                }
            );
        }
    }

    #[test]
    fn previously_paired_controllers_can_switch_hosts() {
        for kind in Kind::ALL {
            assert!(wake(kind).ends_with('.'), "{kind:?}");
        }
        assert!(
            Kind::ALL
                .iter()
                .all(|&k| wake(k) == "Turn it on, or plug in.")
        );
    }

    #[test]
    fn the_headline_counts() {
        let d = |n, player| device(n, Kind::Xbox, player, 0, false);
        assert_eq!(headline(&[]), "No controllers yet");
        assert_eq!(headline(&[d(1, None)]), "1 controller ready");
        assert_eq!(headline(&[d(1, Some(0))]), "1 player ready");
        assert_eq!(
            headline(&[d(1, Some(0)), d(2, Some(1)), d(3, None)]),
            "2 ready, 1 waiting"
        );
        let mut five: Vec<_> = (0..4).map(|n| d(n, Some(n as usize))).collect();
        five.push(d(9, None));
        assert!(headline(&five).ends_with("(full)"));
    }
}
