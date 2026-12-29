//! Connecting a controller, for somebody who has never connected one to a Mac: what to do for each kind, in three
//! steps, and a small state machine that a menu draws. It knows no Apple type. [`Native`](crate::Native) carries out
//! the [`Effect`]s, and [`Hub::devices`](crate::Hub::devices) says which controllers there are.
//!
//! The steps began as Smash Native's controller guide (`ctrl_guide.h`), which the player's friends already know. While the guide
//! is open this app listens ([`finding`](crate::finding)). It pairs Switch 2 controllers itself. Whether it does so with
//! PlayStation and Switch 1 ones too is [`PAIRS_CLASSIC`], and each of the two has its own steps. Newer Xbox controllers can be paired only in the Mac's own settings, so their page says
//! so at once. Anything on a cable just works, and whatever was paired before comes back when its button is pressed.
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
    pub fn guide_for(self, classic: bool) -> &'static Guide {
        match self {
            Self::PlayStation if !classic => &ON_THE_MAC[0],
            Self::SwitchPro if !classic => &ON_THE_MAC[1],
            Self::JoyCon if !classic => &ON_THE_MAC[2],
            // In the order they are declared in.
            _ => &GUIDES[self as usize],
        }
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
pub fn wake(kind: Kind) -> &'static str {
    match Method::of(kind) {
        Method::Xbox => "Press the Xbox button on it.",
        Method::PlayStation => "Press the PS button on it.",
        Method::SwitchPro | Method::Switch2 | Method::JoyCon => "Press any button on it.",
        Method::Cable => "Turn it on, or plug it in.",
    }
}

/// How it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The player clicks Connect in the Mac's Bluetooth settings. Offer a button for [`Effect::OpenBluetoothSettings`].
    BluetoothSettings,
    /// This app pairs it through macOS. Nobody has seen that with every controller, so when nothing comes the Mac's settings
    /// are offered after all.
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
                "Plug it in",
                "to play now",
                "Plug it into your Mac with its USB cable and press any button. This always works.",
            ),
            step(
                "Or no cable:",
                "once on the Mac",
                "Only your Mac itself can connect a newer Xbox controller without a cable. It has to be done once, in its Bluetooth settings.",
            ),
            step(
                "Hold top button",
                "Click Connect",
                "Hold the small round button beside its USB socket until the Xbox button flashes fast. Then click Connect next to its name on the Mac.",
            ),
        ],
        notes: &[("Next time", "Press the Xbox button. It connects by itself.")],
        finish: Finish::BluetoothSettings,
        brief: "Plug it in. To play without a cable it has to be connected once on the Mac.",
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
                "Let go.",
                "It connects here",
                "Halo shows its name below, then connects it. If another controller is already connected, use it to pick the new one.",
            ),
        ],
        notes: &[
            WITH_A_CABLE,
            ("Next time", "Press the PS button. It connects by itself."),
            ("A PS3 controller", "It works with a cable only."),
        ],
        finish: Finish::Here,
        brief: "Unplug it. Hold PS and Create until the light flashes. On PS4: PS and Share.",
    },
    Guide {
        method: Method::SwitchPro,
        tab: "Switch Pro",
        title: "Connect a Switch 1 Pro Controller",
        steps: [
            step(
                "Unplug it",
                "",
                "Pull out its cable, if there is one. Keep it away from a Switch that is on.",
            ),
            step(
                "Hold top button",
                "until lights flash",
                "Hold the small round button beside the USB socket on the controller’s top edge, until the lights at its bottom flash.",
            ),
            step(
                "Let go.",
                "It connects here",
                "Halo shows its name below, then connects it. If another controller is already connected, use it to pick the new one.",
            ),
        ],
        notes: &[
            WITH_A_CABLE,
            ("Next time", "Just press any button. It connects by itself."),
        ],
        finish: Finish::Here,
        brief: "Hold the small round button on its top edge until the lights flash.",
    },
    Guide {
        method: Method::JoyCon,
        tab: "Joy-Con",
        title: "Connect a Switch 1 Joy-Con",
        steps: [
            step(
                "Take it off",
                "the Switch",
                "Slide the Joy-Con off the Switch or its grip.",
            ),
            step(
                "Hold side button",
                "until lights flash",
                "Hold the small round button on the Joy-Con’s flat side, between the four lights and the SR button on a left one, the SL button on a right one, until its lights flash.",
            ),
            step(
                "Let go.",
                "Then the other",
                "Halo shows its name below, then connects it. If another controller is already connected, use it to pick the new one. Then the other Joy-Con: one at a time.",
            ),
        ],
        notes: &TWO_JOY_CONS,
        finish: Finish::Here,
        brief: "Hold the small round button on the flat side until the lights flash. One at a time.",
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
                "It connects here",
                "Halo shows its name below, then connects it. If another controller is already connected, use it to pick the new one. Then the other Joy-Con: one at a time.",
            ),
        ],
        notes: &TWO_JOY_CONS,
        finish: Finish::ByItself,
        brief: "Hold the small round button until the lights move. Joy-Con 2: one at a time.",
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
            "Xbox, PlayStation, Switch and Switch 2 controllers, 8BitDo, Nintendo’s GameCube adapter and most other gamepads.",
        )],
        finish: Finish::ByItself,
        brief: "Works with every kind, at once: plug it in and press any button.",
    },
];

const PLUG_IN: Step = step(
    "Plug it in",
    "to play now",
    "Plug it into your Mac with its USB cable and press any button. This always works.",
);
/// The same three while only the Mac's own settings pair them.
static ON_THE_MAC: [Guide; 3] = [
    Guide {
        method: Method::PlayStation,
        tab: "PlayStation",
        title: "Connect a PS5 or PS4 controller",
        steps: [
            PLUG_IN,
            step(
                "Or no cable:",
                "Hold PS + Create",
                "Unplug it. Hold PS for ten seconds, until its light goes out. Then hold PS and Create until the light flashes. On a PS4 controller: PS and Share.",
            ),
            step(
                "Click Connect",
                "on the Mac, once",
                "Open your Mac’s Bluetooth settings with the button below, and click Connect next to its name. This has to be done only once.",
            ),
        ],
        notes: &[
            ("Next time", "Press the PS button. It connects by itself."),
            ("A PS3 controller", "It works with a cable only."),
        ],
        finish: Finish::BluetoothSettings,
        brief: "Plug it in. To play without a cable it has to be connected once on the Mac.",
    },
    Guide {
        method: Method::SwitchPro,
        tab: "Switch Pro",
        title: "Connect a Switch 1 Pro Controller",
        steps: [
            PLUG_IN,
            step(
                "Or no cable:",
                "Hold top button",
                "Unplug it. Hold the small round button beside the USB socket on its top edge, until the lights at its bottom flash.",
            ),
            step(
                "Click Connect",
                "on the Mac, once",
                "Open your Mac’s Bluetooth settings with the button below, and click Connect next to Pro Controller. This has to be done only once.",
            ),
        ],
        notes: &[("Next time", "Just press any button. It connects by itself.")],
        finish: Finish::BluetoothSettings,
        brief: "Plug it in. To play without a cable it has to be connected once on the Mac.",
    },
    Guide {
        method: Method::JoyCon,
        tab: "Joy-Con",
        title: "Connect a Switch 1 Joy-Con",
        steps: [
            step(
                "Take it off",
                "the Switch",
                "Slide the Joy-Con off the Switch or its grip. It has no socket for a cable.",
            ),
            step(
                "Hold side button",
                "until lights flash",
                "Hold the small round button on the Joy-Con’s flat side, between the four lights and the SR button on a left one, the SL button on a right one, until its lights flash.",
            ),
            step(
                "Click Connect",
                "on the Mac, once",
                "Open your Mac’s Bluetooth settings with the button below, and click Connect next to its name. Then the other Joy-Con. This has to be done only once.",
            ),
        ],
        notes: &TWO_JOY_CONS,
        finish: Finish::BluetoothSettings,
        brief: "It has to be connected once on the Mac, in its Bluetooth settings.",
    },
];

/// Whether this app can use Bluetooth. Without it a new controller has to be connected in the Mac's own settings.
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

    /// Whether the last step for this kind is one on the Mac, with the mouse: always, or because the way here is closed.
    pub fn needs_mac(&self, bluetooth: Bluetooth) -> bool {
        let Stage::Connect { method, late } = self.stage else {
            return false;
        };
        match self.guide_of(method).finish {
            Finish::BluetoothSettings => true,
            Finish::Here => {
                late || matches!(
                    bluetooth,
                    Bluetooth::Off | Bluetooth::Denied | Bluetooth::NotPossible
                )
            }
            Finish::ByItself => {
                method == Method::Switch2 && matches!(bluetooth, Bluetooth::Off | Bluetooth::Denied)
            }
        }
    }

    /// One sentence for the bottom of the page, when something is in the way.
    pub fn hint(&self, bluetooth: Bluetooth) -> Option<&'static str> {
        let Stage::Connect { method, late } = self.stage else {
            return None;
        };
        let finish = self.guide_of(method).finish;
        match bluetooth {
            _ if method == Method::Cable => {}
            Bluetooth::Asking => return Some("Your Mac is asking about Bluetooth. Click Allow."),
            Bluetooth::Off => return Some("Bluetooth is off. Turn it on in System Settings."),
            Bluetooth::Denied if finish == Finish::ByItself => {
                return Some(
                    "Bluetooth isn’t allowed for Halo. Turn it on in System Settings, Privacy & Security, Bluetooth. Or use a cable.",
                );
            }
            Bluetooth::NotPossible if finish == Finish::ByItself => {
                return Some("Use a cable for this controller.");
            }
            Bluetooth::Denied | Bluetooth::NotPossible if finish == Finish::Here => {
                return Some(match method {
                    // It has no socket for one.
                    Method::JoyCon => {
                        "Bluetooth isn’t allowed for Halo, so connect it in your Mac’s Bluetooth settings."
                    }
                    _ => {
                        "Bluetooth isn’t allowed for Halo, so connect it in your Mac’s Bluetooth settings. Or use a cable."
                    }
                });
            }
            _ => {}
        }
        late.then_some(match method {
            Method::Cable => {
                "Still nothing? Try another cable: some only charge. Or try another USB socket."
            }
            Method::Xbox => "Still nothing? A cable always works.",
            Method::Switch2 => {
                "Still nothing? Charge it for a moment, then hold the round button again. A cable works too."
            }
            Method::JoyCon => {
                "Still nothing? Repeat step 2 until the lights flash. Or connect it once in your Mac’s Bluetooth settings."
            }
            _ => {
                "Still nothing? Repeat step 2 until the light flashes. Or connect it once in your Mac’s Bluetooth settings. A cable works too."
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
            // Only what this app cannot pair at all begins with the Mac's settings.
            let by_the_mac = matches!(
                method,
                Method::PlayStation | Method::SwitchPro | Method::JoyCon
            );
            assert_eq!(
                guide.finish == Finish::BluetoothSettings,
                method == Method::Xbox || by_the_mac && !classic
            );
            // Then it says so, and names the way that is open now.
            if guide.finish == Finish::BluetoothSettings {
                assert!(guide.brief.contains("on the Mac") && !guide.brief.contains("here"));
                let said: String = guide.steps.iter().map(|s| s.text).collect();
                assert!(
                    said.contains("once") && said.contains("cable"),
                    "{method:?}"
                );
            }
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
        assert_eq!(
            p.event(Event::Settings, at(20), &[]),
            [Effect::OpenBluetoothSettings]
        );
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
        let page_of = |classic, method, bluetooth, wait| {
            let mut p = Pairing::new(classic);
            p.event(Event::Open, at(0), &[]);
            p.event(Event::Choose(method), at(0), &[]);
            p.update(wait, &[]);
            let words = p.hint(bluetooth).unwrap_or_default();
            assert!(!words.contains("forget"), "{words}");
            (p.needs_mac(bluetooth), words)
        };
        let page = |method, bluetooth, wait| page_of(true, method, bluetooth, wait);
        let (soon, late) = (at(1000), LATE);
        // While only the Mac pairs them, their pages say so at once, whatever Bluetooth says.
        for method in [Method::PlayStation, Method::SwitchPro, Method::JoyCon] {
            for state in [Bluetooth::On, Bluetooth::Denied, Bluetooth::NotPossible] {
                assert_eq!(page_of(false, method, state, soon), (true, ""));
            }
        }
        // A newer Xbox controller: said at once.
        assert!(page(Method::Xbox, Bluetooth::On, soon).0);
        for method in [Method::PlayStation, Method::SwitchPro, Method::JoyCon] {
            assert_eq!(page(method, Bluetooth::On, soon), (false, ""));
            let (mac, words) = page(method, Bluetooth::On, late);
            assert!(mac && words.contains("Mac’s Bluetooth settings"));
            assert_eq!(words.contains("cable"), method != Method::JoyCon);
            for closed in [Bluetooth::Off, Bluetooth::Denied, Bluetooth::NotPossible] {
                let (mac, words) = page(method, closed, soon);
                let way = ["Mac’s Bluetooth settings", "System Settings"];
                let named = way.iter().any(|w| words.contains(w));
                assert!(mac && named, "{method:?} {closed:?}: {words}");
                assert!(method != Method::JoyCon || !words.contains("cable"));
            }
        }
        for (state, word, mac) in [
            (Bluetooth::Asking, "Allow", false),
            (Bluetooth::Off, "off", true),
            (Bluetooth::Denied, "isn’t allowed", true),
            (Bluetooth::NotPossible, "cable", false),
        ] {
            let said = page(Method::Switch2, state, soon);
            assert!(said.0 == mac && said.1.contains(word), "{said:?}");
        }
        assert_eq!(page(Method::Switch2, Bluetooth::On, soon), (false, ""));
        // A cable needs none of it.
        assert_eq!(page(Method::Cable, Bluetooth::Denied, soon), (false, ""));
        assert!(
            page(Method::Cable, Bluetooth::On, late)
                .1
                .contains("another cable")
        );
    }

    #[test]
    fn every_kind_has_a_button_that_brings_it_back() {
        for kind in Kind::ALL {
            assert!(wake(kind).ends_with('.'), "{kind:?}");
        }
        assert!(wake(Kind::DualSense).contains("PS button"));
        assert!(wake(Kind::JoyConLeft).contains("any button"));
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
