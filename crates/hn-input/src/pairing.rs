//! Connecting a controller, for somebody who has never connected one to a Mac: what to do for each kind, in three
//! steps, and a small state machine that a menu draws. It knows no Apple type. [`Native`](crate::Native) carries out
//! the [`Effect`]s, and [`Hub::devices`](crate::Hub::devices) says which controllers there are.
//!
//! The steps and their words are Smash Native's controller guide (`ctrl_guide.h`), which the user's friends already know.
//! macOS pairs Xbox, PlayStation and Switch 1 controllers itself, in System Settings; a Switch 2 controller is paired
//! by this app; anything on a cable just works.
use crate::{DeviceId, DeviceStatus, Kind, PLAYERS};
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
    /// The cable first: it is the only way that never needs a mouse.
    pub const ALL: [Self; 6] = [
        Self::Cable,
        Self::Xbox,
        Self::PlayStation,
        Self::SwitchPro,
        Self::JoyCon,
        Self::Switch2,
    ];
    pub fn guide(self) -> &'static Guide {
        // In the order they are declared in.
        &GUIDES[self as usize]
    }
    fn effects(self) -> &'static [Effect] {
        match self {
            Self::Switch2 => &[Effect::ListenForSwitch2],
            Self::Cable => &[],
            _ => &[Effect::LookForControllers],
        }
    }
}

/// How it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The player clicks Connect in the Mac's Bluetooth settings. Offer a button for [`Effect::OpenBluetoothSettings`].
    BluetoothSettings,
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
}

const fn step(a: &'static str, b: &'static str, text: &'static str) -> Step {
    Step {
        short: [a, b],
        text,
    }
}
const WITH_A_CABLE: (&str, &str) = (
    "With a cable",
    "Plug it into your Mac and press any button.",
);
/// One alone has one stick and no triggers, so nobody can aim and fire with it.
const TWO_JOY_CONS: [(&str, &str); 2] = [
    (
        "Halo needs both Joy-Cons",
        "One player uses the left and the right one together.",
    ),
    (
        "They do not join?",
        "Hold L on the left and R on the right one for 3 seconds.",
    ),
];

static GUIDES: [Guide; 6] = [
    Guide {
        method: Method::Xbox,
        tab: "Xbox",
        title: "Connect an Xbox controller",
        steps: [
            step(
                "Press Xbox",
                "to turn on",
                "Press the Xbox button to turn it on.",
            ),
            step(
                "Hold top button",
                "until Xbox flashes",
                "Hold the small round button beside the USB socket on its top edge, until the Xbox button flashes fast.",
            ),
            step(
                "Click Connect",
                "in Bluetooth",
                "On your Mac, open System Settings, then Bluetooth. Click Connect next to its name.",
            ),
        ],
        notes: &[
            WITH_A_CABLE,
            ("Next time", "Press the Xbox button. It connects by itself."),
        ],
        finish: Finish::BluetoothSettings,
    },
    Guide {
        method: Method::PlayStation,
        tab: "PlayStation",
        title: "Connect a PS5 or PS4 controller",
        steps: [
            step(
                "Unplug it",
                "Hold PS until off",
                "Pull out its cable, then hold the PS button for ten seconds, until its light goes out.",
            ),
            step(
                "Hold PS + Create",
                "until light flashes",
                "On a PS5 controller, hold PS and Create together until the light flashes. On a PS4 controller, hold PS and Share.",
            ),
            step(
                "Click Connect",
                "in Bluetooth",
                "On your Mac, open System Settings, then Bluetooth. Click Connect next to its name.",
            ),
        ],
        notes: &[
            WITH_A_CABLE,
            ("Next time", "Press the PS button. It connects by itself."),
            ("A PS3 controller", "It works with a cable only."),
        ],
        finish: Finish::BluetoothSettings,
    },
    Guide {
        method: Method::SwitchPro,
        tab: "Switch Pro",
        title: "Connect a Switch 1 Pro Controller",
        steps: [
            step(
                "Open Bluetooth",
                "settings",
                "On your Mac, open System Settings, then Bluetooth.",
            ),
            step(
                "Hold top button",
                "until lights flash",
                "Hold the small round button beside the USB socket on the controller's top edge, until the lights at its bottom flash.",
            ),
            step(
                "Click Connect",
                "on your Mac",
                "Click Connect next to Pro Controller on your Mac.",
            ),
        ],
        notes: &[
            WITH_A_CABLE,
            ("Next time", "Just press any button. It connects by itself."),
        ],
        finish: Finish::BluetoothSettings,
    },
    Guide {
        method: Method::JoyCon,
        tab: "Joy-Con",
        title: "Connect a Switch 1 Joy-Con",
        steps: [
            step(
                "Open Bluetooth",
                "settings",
                "On your Mac, open System Settings, then Bluetooth.",
            ),
            step(
                "Hold side button",
                "until lights flash",
                "Hold the small round button on the Joy-Con's flat side, between the four lights and the SR button on a left one, the SL button on a right one, until its lights flash.",
            ),
            step(
                "Click Connect",
                "on your Mac",
                "Click Connect next to its name on your Mac. Repeat for the other Joy-Con.",
            ),
        ],
        notes: &TWO_JOY_CONS,
        finish: Finish::BluetoothSettings,
    },
    Guide {
        method: Method::Switch2,
        tab: "Switch 2",
        title: "Connect a Switch 2 controller",
        steps: [
            step(
                "Allow Bluetooth",
                "if asked",
                "If your Mac asks about Bluetooth, click Allow.",
            ),
            step(
                "Hold round button",
                "until lights move",
                "Hold the small round button until the lights move: on the flat side of a Joy-Con 2, or on the top edge of a Pro Controller 2 beside the USB socket.",
            ),
            step(
                "Let go.",
                "It connects",
                "Let go. It connects automatically. Repeat for the other Joy-Con. Next time, just press any button.",
            ),
        ],
        notes: &TWO_JOY_CONS,
        finish: Finish::ByItself,
    },
    Guide {
        method: Method::Cable,
        tab: "Cable",
        title: "Plug a controller in",
        steps: [
            step(
                "Plug it in",
                "to your Mac",
                "Connect the controller to your Mac with its USB cable, or plug in its wireless receiver.",
            ),
            step(
                "Wait a moment",
                "",
                "Give your Mac two or three seconds to find it.",
            ),
            step(
                "Press",
                "any button",
                "Press any button on it, and it joins.",
            ),
        ],
        notes: &[(
            "Works this way",
            "Xbox, PlayStation, Switch and Switch 2 controllers, 8BitDo and most other gamepads.",
        )],
        finish: Finish::ByItself,
    },
];

/// Whether this app can use Bluetooth, which only Switch 2 controllers need. macOS pairs all others without asking.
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
    LookForControllers,
    /// Uses Bluetooth from this app, so macOS asks the player the first time.
    ListenForSwitch2,
    StopLooking,
    OpenBluetoothSettings,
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
    /// The player asks for the Mac's settings.
    Settings,
    Back,
    Close,
}

/// Nothing came for this long: say what usually helps.
const LATE: Duration = Duration::from_secs(45);
/// "Player 2 is in" stays this long.
const WELCOME: Duration = Duration::from_millis(2500);

/// The guide, from opened to closed.
#[derive(Clone, Debug, Default)]
pub struct Pairing {
    stage: Stage,
    since: Duration,
    method: Option<Method>,
    /// Every controller that is no newcomer any more.
    met: Vec<DeviceId>,
    looking: bool,
}

impl Pairing {
    pub fn stage(&self) -> &Stage {
        &self.stage
    }
    pub fn is_open(&self) -> bool {
        self.stage != Stage::Closed
    }
    /// The words for the page that is open.
    pub fn guide(&self) -> Option<&'static Guide> {
        match &self.stage {
            Stage::Connect { method, .. } => Some(method.guide()),
            _ => None,
        }
    }

    /// `now` is any clock that only goes forward. Give the same one to [`update`](Self::update).
    pub fn event(&mut self, event: Event, now: Duration, devices: &[DeviceStatus]) -> Vec<Effect> {
        match event {
            Event::Open if !self.is_open() => {
                self.met = devices.iter().map(|d| d.id).collect();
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
            Event::Settings if self.is_open() => vec![Effect::OpenBluetoothSettings],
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

    fn go(&mut self, stage: Stage, now: Duration) -> Vec<Effect> {
        let mut effects = vec![];
        let connect = match stage {
            Stage::Connect { method, .. } => method.effects(),
            _ => &[],
        };
        // The search goes on while somebody is being welcomed: the second Joy-Con comes right after the first.
        let ends = matches!(stage, Stage::Closed | Stage::Choose) || !connect.is_empty();
        if self.looking && ends {
            effects.push(Effect::StopLooking);
            self.looking = false;
        }
        if !connect.is_empty() {
            effects.extend_from_slice(connect);
            self.looking = true;
        }
        if stage == Stage::Closed {
            self.met.clear();
        }
        (self.stage, self.since) = (stage, now);
        effects
    }

    /// Call it a few times a second, and whenever a controller came or went.
    pub fn update(&mut self, now: Duration, devices: &[DeviceStatus]) -> Vec<Effect> {
        if !self.is_open() {
            return vec![];
        }
        let fresh = devices.iter().rfind(|d| !self.met.contains(&d.id));
        self.met.clear();
        self.met.extend(devices.iter().map(|d| d.id));
        if let Some(d) = fresh {
            // A half that joins its pair changes the controller, and is worth a word too.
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

    /// One sentence for the bottom of the page, when something is in the way.
    pub fn hint(&self, bluetooth: Bluetooth) -> Option<&'static str> {
        let Stage::Connect { method, late } = self.stage else {
            return None;
        };
        if method == Method::Switch2 {
            match bluetooth {
                Bluetooth::Asking => return Some("Your Mac asks about Bluetooth. Click Allow."),
                Bluetooth::Off => return Some("Bluetooth is off. Turn it on in System Settings."),
                Bluetooth::Denied => {
                    return Some(
                        "Bluetooth is not allowed for this app. Turn it on in System Settings, Privacy & Security, Bluetooth. Or use a cable.",
                    );
                }
                Bluetooth::NotPossible => return Some("Use a cable for this controller."),
                Bluetooth::On | Bluetooth::Unknown => {}
            }
        }
        late.then_some(match method {
            Method::Cable => {
                "Still nothing? Try another cable: some only charge. Or try another USB socket."
            }
            Method::Switch2 => {
                "Still nothing? Charge it for a moment, then hold the round button again. A cable works too."
            }
            _ => {
                "Still nothing? If the controller is in the Bluetooth list already, forget it there and start again. A cable works too."
            }
        })
    }
}

/// "3 players ready", for the top of a guide or a lobby.
pub fn headline(devices: &[DeviceStatus]) -> String {
    let playing = devices.iter().filter(|d| d.player.is_some()).count();
    let waiting = devices.len() - playing;
    let s = |n| if n == 1 { "" } else { "s" };
    match (playing, waiting) {
        (0, 0) => "No controllers connected".into(),
        (0, n) => format!("{n} controller{} connected", s(n)),
        (n, 0) => format!("{n} player{} ready", s(n)),
        (PLAYERS, _) => format!("{PLAYERS} players ready, that is everyone"),
        (n, m) => format!("{n} player{} ready, {m} more to join", s(n)),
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
            id: DeviceId::for_tests(n),
            name: kind.name().into(),
            kind,
            player,
            presses,
            held,
            ..DeviceStatus::for_tests()
        }
    }

    #[test]
    fn every_kind_has_a_guide_of_its_own() {
        for method in Method::ALL {
            let guide = method.guide();
            assert_eq!(guide.method, method);
            for step in guide.steps {
                assert!(!step.short[0].is_empty() && step.text.ends_with('.'));
            }
            assert!(!guide.notes.is_empty());
            // Only what macOS pairs itself ends in its settings.
            assert_eq!(
                guide.finish == Finish::BluetoothSettings,
                method.effects() == [Effect::LookForControllers]
            );
        }
        // The one way that needs no mouse is offered first, and nobody is sent to play with half a pair.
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
        assert!(
            p.event(Event::Open, at(0), std::slice::from_ref(&old))
                .is_empty()
        );
        assert_eq!(*p.stage(), Stage::Choose);
        // The one who opened it is no newcomer: their buttons work.
        p.update(at(5), std::slice::from_ref(&old));
        assert_eq!(*p.stage(), Stage::Choose);
        assert_eq!(
            p.event(Event::Choose(Method::JoyCon), at(10), &[]),
            [Effect::LookForControllers]
        );
        assert_eq!(p.guide().unwrap().tab, "Joy-Con");
        assert_eq!(
            p.event(Event::Settings, at(20), &[]),
            [Effect::OpenBluetoothSettings]
        );
        // The next page starts another search.
        assert_eq!(
            p.event(Event::Turn(1), at(30), &[]),
            [Effect::StopLooking, Effect::ListenForSwitch2]
        );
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
        assert_eq!(
            p.update(at(4600), &[old.clone(), new]),
            [Effect::StopLooking, Effect::ListenForSwitch2]
        );
        assert_eq!(p.guide().unwrap().method, Method::Switch2);
        assert_eq!(p.event(Event::Close, at(5000), &[]), [Effect::StopLooking]);
        assert!(!p.is_open() && p.update(at(6000), &[old]).is_empty());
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

    #[test]
    fn only_switch_2_controllers_ask_for_bluetooth() {
        let mut p = Pairing::default();
        p.event(Event::Open, at(0), &[]);
        p.event(Event::Choose(Method::Xbox), at(0), &[]);
        assert_eq!(p.hint(Bluetooth::Denied), None);
        p.event(Event::Choose(Method::Switch2), at(0), &[]);
        for (state, word) in [
            (Bluetooth::Asking, "Allow"),
            (Bluetooth::Off, "off"),
            (Bluetooth::Denied, "not allowed"),
            (Bluetooth::NotPossible, "cable"),
        ] {
            assert!(p.hint(state).unwrap().contains(word));
        }
        assert_eq!(p.hint(Bluetooth::On), None);
    }

    #[test]
    fn the_headline_counts() {
        let d = |n, player| device(n, Kind::Xbox, player, 0, false);
        assert_eq!(headline(&[]), "No controllers connected");
        assert_eq!(headline(&[d(1, None)]), "1 controller connected");
        assert_eq!(headline(&[d(1, Some(0))]), "1 player ready");
        assert_eq!(
            headline(&[d(1, Some(0)), d(2, Some(1)), d(3, None)]),
            "2 players ready, 1 more to join"
        );
        let mut five: Vec<_> = (0..4).map(|n| d(n, Some(n as usize))).collect();
        five.push(d(9, None));
        assert!(headline(&five).ends_with("that is everyone"));
    }
}
