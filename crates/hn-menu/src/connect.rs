//! Connecting a controller: hn-input's guide as a page of the menu. The app hands in what hn-input knows
//! ([`Room::air`], [`Room::controllers`]) and carries out what the guide asks for ([`Command::Controllers`]).
use crate::{
    Command, Device, KnownPad, Remembered, Room, ScreenPage, Zone, known,
    nobody::{Nobody, Scene, Step},
};
use hn_input::{
    DeviceId, DeviceStatus, Kind,
    finding::{Finder, Heard, Look, PAIRS_CLASSIC, Say, Spot},
    pairing::{Bluetooth, Effect, Event, Method, Pairing, Stage, wake},
};
use std::time::Duration;

/// So many that are calling have a button of their own. Nobody holds more at once.
pub(crate) const CALLERS: usize = 3;

/// The next thing to do with one that is connected, with the sign that is printed on its button.
pub(crate) fn how_to_join(kind: Kind) -> String {
    if kind.is_sideways() {
        return "Connect the other half too.".into();
    }
    let pad = Device {
        kind: Some(kind),
        ..Device::default()
    };
    let button = match pad.printed(kind.confirm()) {
        None | Some("Bottom") => "the bottom button",
        Some(sign) => sign,
    };
    format!("Press {button} on it to join.")
}

const GONE: &str = "That controller stopped pairing. Hold its pairing button again, then pick it.";

/// What the page needs to know.
#[derive(Clone, Debug)]
pub struct Connecting {
    pub guide: Pairing,
    pub there: Vec<DeviceStatus>,
    pub bluetooth: Bluetooth,
    /// What Bluetooth hears while the page is open. What it hears now is in `next` until the page is compared with it.
    heard: Heard,
    next: Option<Heard>,
    pub finder: Finder,
    /// The controllers of earlier evenings: [`Places::remembered`](crate::Places::remembered).
    pub kept: Vec<Remembered>,
    /// This app pairs PlayStation and Switch 1 controllers itself.
    classic: bool,
    /// Halo is in front of all other apps: [`Desk::set_in_front`](crate::Desk::set_in_front).
    pub(crate) in_front: bool,
    /// The page is open, but listens to nothing, because another app is in front.
    resting: bool,
    pub(crate) nobody: Nobody,
    /// Those that were there at the last look.
    met: Vec<(DeviceId, Kind)>,
}
impl Default for Connecting {
    fn default() -> Self {
        Self::new(PAIRS_CLASSIC)
    }
}

impl Connecting {
    /// `classic` is [`PAIRS_CLASSIC`]. Only a test gives another one.
    pub fn new(classic: bool) -> Self {
        Self {
            guide: Pairing::new(classic),
            finder: Finder::new(classic),
            classic,
            in_front: true,
            resting: false,
            there: vec![],
            bluetooth: Bluetooth::Unknown,
            heard: Heard::default(),
            next: None,
            kept: vec![],
            nobody: Nobody::default(),
            met: vec![],
        }
    }
    /// A run that ends by itself, for a check, must not have macOS ask anything.
    pub fn never_ask(&mut self) {
        self.nobody.may_ask = false
    }
    /// The controllers of the page that lists them.
    pub fn known(&self) -> Vec<KnownPad> {
        known::known(&self.there, &self.heard.listed, &self.kept)
    }
    fn now(now: f64) -> Duration {
        Duration::from_secs_f64(now.max(0.))
    }
    pub(crate) fn say(&self, now: f64) -> Say {
        self.finder.say(&self.heard, Self::now(now))
    }
    /// Those that a press connects: the ones that wait for a choice, or the one that failed and is calling again.
    pub(crate) fn callers(&self, now: f64) -> Vec<(Spot, Kind)> {
        match self.say(now) {
            Say::Choose(mut all) => {
                all.truncate(CALLERS);
                all
            }
            Say::Failed(kind) => {
                let failed = self.finder.failed();
                let calls = |s: &Spot| self.heard.callers.iter().any(|c| c.spot == *s && !c.known);
                failed
                    .filter(calls)
                    .map(|s| (s, kind))
                    .into_iter()
                    .collect()
            }
            _ => vec![],
        }
    }
    /// The Mac's own settings are a way for what is on the page now.
    pub(crate) fn offers_settings(&self, now: f64) -> bool {
        let failed =
            matches!(self.say(now), Say::Failed(kind) if Method::of(kind) != Method::Switch2);
        failed || self.guide.needs_mac(self.bluetooth)
    }
    /// One or two sentences on what is going on, or what is in the way.
    pub fn status(&self, now: f64) -> String {
        let hint = self.guide.hint(self.bluetooth);
        match self.say(now) {
            Say::Soon(kind, seconds) => format!(
                "Found: {}. Connecting in {seconds} second{}. Not yours? Turn it off.",
                kind.name(),
                if seconds == 1 { "" } else { "s" }
            ),
            Say::Choose(all) if all.len() == 1 => {
                format!("Found: {}. Pick it here to connect it.", all[0].1.name())
            }
            Say::Choose(_) => "More than one controller found. Pick yours here, or turn the others off.".into(),
            Say::Pairing(kind) => format!("Connecting: {}. This can take half a minute.", kind.name()),
            Say::Failed(kind) if Method::of(kind) == Method::Switch2 => format!(
                "{} did not connect. Plug it in to play now. Or hold its round button and pick it here.",
                kind.name()
            ),
            Say::Failed(kind) => format!(
                "{} did not connect. Plug it in to play now, or connect it once in your Mac’s Bluetooth settings.",
                kind.name()
            ),
            Say::JustPress(kind) => {
                format!("This Mac knows it already: {}. {}", kind.name(), wake(kind))
            }
            Say::Nothing | Say::Listening => match (hint, self.bluetooth) {
                (Some(hint), _) => hint.into(),
                // A page with its own steps has its own words.
                _ if self.guide.guide().is_some() => String::new(),
                (_, Bluetooth::On) if self.classic => {
                    "Halo is looking for controllers now. The buttons for each kind are above.".into()
                }
                (_, Bluetooth::On) => "Halo is looking for new Switch 2 controllers and any controller used here before.".into(),
                (_, Bluetooth::Asking) => "Your Mac is asking about Bluetooth. Click Allow.".into(),
                (_, Bluetooth::Off) => {
                    "Bluetooth is off, so only a cable works. Turn Bluetooth on in System Settings.".into()
                }
                (_, Bluetooth::Denied) => {
                    "Bluetooth isn’t allowed for Halo, so Switch 2 controllers need a cable. Other controllers still work.".into()
                }
                _ => String::new(),
            },
        }
    }
    /// Whether [`Self::status`] is about something that goes well, or wants a click.
    pub(crate) fn is_getting_on(&self, now: f64) -> bool {
        match self.say(now) {
            Say::Failed(_) => false,
            Say::Nothing => self.bluetooth == Bluetooth::Asking,
            Say::Listening => self.guide.hint(self.bluetooth).is_none(),
            _ => true,
        }
    }
    /// Behind another app nothing is listened for: the buttons and the air there are somebody else's. A pairing that has
    /// begun is not cut in half, and while macOS asks about Bluetooth, listening is what it asks for.
    fn rest(&mut self, now: f64) -> Option<Effect> {
        let busy = matches!(self.say(now), Say::Pairing(_));
        let open = self.guide.is_open();
        let rest = open && !self.in_front && !busy && self.bluetooth == Bluetooth::On;
        let changed = std::mem::replace(&mut self.resting, rest) != rest;
        (changed && open).then_some(match rest {
            true => Effect::StopLooking,
            false => Effect::Listen,
        })
    }
    /// A controller that was not there at the last look. A half that joins its pair counts.
    fn arrived(&mut self) -> Option<Kind> {
        let new = |d: &&DeviceStatus| {
            let before = self.met.iter().find(|(id, _)| *id == d.id);
            before.is_none_or(|(_, kind)| kind.is_sideways() && !d.kind.is_sideways())
        };
        let kind = self.there.iter().rfind(new).map(|d| d.kind);
        self.met = self.there.iter().map(|d| (d.id, d.kind)).collect();
        kind
    }
}

impl Room {
    fn guide_clock(&self) -> Duration {
        Connecting::now(self.now)
    }
    /// What Bluetooth hears: [`hn_input::Native::air`]. Call it every tick, before [`Self::controllers`].
    pub fn air(&mut self, heard: Heard) {
        self.connecting.next = Some(heard)
    }
    /// Every controller there is, and the Mac's Bluetooth. Call it every tick, after [`Party::update`](crate::Party).
    /// True when the page has to be painted again.
    pub fn controllers(&mut self, there: Vec<DeviceStatus>, bluetooth: Bluetooth) -> bool {
        let (now, seconds) = (self.guide_clock(), self.now);
        let guide_is_open = matches!(self.page, ScreenPage::Connect | ScreenPage::Known);
        let shown = |c: &Connecting, known: bool| {
            let listed = known.then(|| c.known());
            let line = (c.status(seconds), c.callers(seconds));
            (c.guide.stage().clone(), c.bluetooth, line, listed)
        };
        let (at, known) = (self.current(), self.page == ScreenPage::Known);
        let c = &mut self.connecting;
        let before = guide_is_open.then(|| shown(c, known));
        let asked = c.bluetooth;
        (c.there, c.bluetooth) = (there, bluetooth);
        if let Some(heard) = c.next.take() {
            c.heard = heard
        }
        let mut effects = c.guide.update(now, &c.there);
        effects.extend(c.rest(seconds));
        let (failed, arrived) = (c.finder.failed(), c.arrived());
        effects.extend(c.finder.update(&Look {
            now,
            open: self.page == ScreenPage::Connect && !self.in_game,
            seen: c.in_front,
            alone: c.there.iter().all(|d| d.kind.is_sideways()),
            bluetooth,
            heard: &c.heard,
            arrived,
        }));
        // What did not work goes on at the steps for its kind, where the way that is left stands.
        if let (None, Some(_), Say::Failed(kind)) = (failed, c.finder.failed(), c.say(seconds))
            && matches!(c.guide.stage(), Stage::Choose | Stage::Connect { .. })
        {
            effects.extend(
                c.guide
                    .event(Event::Choose(Method::of(kind)), now, &c.there),
            );
        }
        if known::remember(&mut c.kept, &c.there) {
            self.commands.push(Command::Remember);
        }
        self.commands
            .extend(effects.into_iter().map(Command::Controllers));
        // A line that comes or goes moves the others. What A does stays the same.
        if guide_is_open && self.current() != at {
            let actions = self.actions();
            let place = actions.iter().position(|z| Some(*z) == at);
            self.cursor = place.unwrap_or(0);
            // Whoever was about to press reads why nothing happens. One that is being connected has its own words.
            let quiet = matches!(
                self.connecting.say(seconds),
                Say::Choose(_) | Say::Listening
            );
            if quiet && place.is_none() && matches!(at, Some(Zone::Caller(_))) {
                self.flash(GONE, 4.)
            }
        }
        let c = &self.connecting;
        let changed = match before {
            Some(before) => before != shown(c, known),
            None => self.page == ScreenPage::Setup && asked != c.bluetooth,
        };
        self.look_after_nobody() || changed
    }
    /// Without a controller the menu has to go on by itself.
    fn look_after_nobody(&mut self) -> bool {
        let c = &mut self.connecting;
        let step = c.nobody.look(&Scene {
            now: self.now,
            page: self.page,
            in_game: self.in_game,
            in_front: c.in_front,
            bluetooth: c.bluetooth,
            connected: !c.there.is_empty(),
            playing: {
                let mut seats = self.party.seats.iter();
                seats.any(|s| s.online && !s.device.is_half())
            },
            greeting: matches!(c.guide.stage(), Stage::Found { .. } | Stage::Joined { .. }),
        });
        match step {
            None => return false,
            Some(Step::Setup) => self.open(ScreenPage::Setup),
            Some(Step::Ask) => self.commands.push(Command::Controllers(Effect::Listen)),
            Some(Step::GoOn) => self.act(Zone::SetUp),
            Some(Step::Connect) => self.act(Zone::Connect),
            Some(Step::Lobby) => self.open(ScreenPage::Lobby),
        }
        true
    }
    pub(crate) fn guide_event(&mut self, event: Event) {
        let now = self.guide_clock();
        let c = &mut self.connecting;
        let effects = c.guide.event(event, now, &c.there);
        self.commands
            .extend(effects.into_iter().map(Command::Controllers));
        self.commands.push(Command::Refresh);
    }
    /// The kind of controller whose steps are on the page.
    pub(crate) fn guide_method(&self) -> Option<Method> {
        match self.connecting.guide.stage() {
            Stage::Connect { method, .. } => Some(*method),
            _ => None,
        }
    }
    /// What can be chosen on the page: the six kinds first, because the shoulder buttons go through them.
    pub(crate) fn connect_actions(&self) -> Vec<Zone> {
        let mut all: Vec<_> = (0..Method::ALL.len()).map(Zone::Method).collect();
        if self.connecting.offers_settings(self.now) {
            all.push(Zone::BluetoothSettings)
        }
        all.push(Zone::KnownPads);
        let callers = self.connecting.callers(self.now);
        all.extend(callers.into_iter().map(|(spot, _)| Zone::Caller(spot)));
        all
    }
    /// Somebody picks one that is calling: the one whose name was on the button, or none.
    pub(crate) fn choose_caller(&mut self, spot: Spot) {
        let callers = self.connecting.callers(self.now);
        match callers.iter().any(|(there, _)| *there == spot) {
            true => self.connecting.finder.choose(spot),
            false => self.flash(GONE, 4.),
        }
    }
    /// A line of the page that lists the controllers: to its steps, or to its player's controls.
    pub(crate) fn choose_known(&mut self, i: usize) {
        use crate::Whereabouts::*;
        let Some(pad) = self.connecting.known().into_iter().nth(i) else {
            return;
        };
        match pad.place {
            Player(player) if player < self.party.seats.len() => {
                self.seat = player;
                self.open(ScreenPage::Controls);
            }
            Player(_) | Waiting => {
                self.flash(format!("It is connected. {}", how_to_join(pad.kind)), 4.)
            }
            OnTheMac | Away => {
                self.act(Zone::Connect);
                self.guide_event(Event::Choose(Method::of(pad.kind)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No PlayStation controller has an A, and half a pair of Joy-Cons cannot join.
    #[test]
    fn a_controller_is_told_of_a_button_that_it_has() {
        for (kind, words) in [
            (Kind::Xbox, "Press A on it to join."),
            (Kind::DualSense, "Press × on it to join."),
            (Kind::Switch2Pro, "Press A on it to join."),
            (Kind::Generic, "Press the bottom button on it to join."),
            (Kind::JoyConLeft, "Connect the other half too."),
        ] {
            assert_eq!(how_to_join(kind), words, "{kind:?}");
        }
    }
}
