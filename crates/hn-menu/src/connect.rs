//! Connecting a controller: hn-input's guide as a page of the menu. The app hands in what hn-input knows
//! ([`Room::air`], [`Room::controllers`]) and carries out what the guide asks for ([`Command::Controllers`]).
use crate::{
    Command, Remembered, Room, ScreenPage, Zone, known,
    nobody::{Nobody, Scene, Step},
};
use hn_input::{
    DeviceId, DeviceStatus, Kind,
    finding::{Discovery, Finder, Heard, Look, PAIRS_CLASSIC, Say, Spot},
    pairing::{Bluetooth, Effect, Event, Method, Pairing, Stage, wake},
    words,
};
use std::time::Duration;

/// So many that are calling have a button of their own. Nobody holds more at once.
pub(crate) const CALLERS: usize = 3;

const GONE: &str = "Stopped connecting. Hold button again.";

/// Events from the Xbox adapter. The public discovery call alone cannot infer a system prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XboxStep {
    Connecting,
    Asking,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub spot: Option<Spot>,
    pub kind: Kind,
    pub step: XboxStep,
}
impl Pending {
    pub fn label(self) -> &'static str {
        match self.step {
            XboxStep::Connecting => words::CONNECTING,
            XboxStep::Asking => words::MAC_CONNECT,
            XboxStep::Failed => words::FAILED,
        }
    }
}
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
    radio: bool,
    wireless: bool,
    attempt: Option<f64>,
    pub(crate) launching: bool,
    pub(crate) pending: Vec<Pending>,
    xbox: Option<(XboxStep, f64)>,
    pub(crate) nobody: Nobody,
    /// Those that were there at the last look.
    met: Vec<(DeviceId, Kind)>,
    waiting: Option<f64>,
    welcome: Option<(DeviceId, f64)>,
    timed_out: bool,
}
/// Nothing has come for this long after that: say what usually helps.
const LATE: f64 = 30.;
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
            radio: false,
            wireless: false,
            attempt: None,
            pending: vec![],
            xbox: None,
            launching: false,
            there: vec![],
            bluetooth: Bluetooth::Unknown,
            heard: Heard::default(),
            next: None,
            kept: vec![],
            nobody: Nobody::default(),
            met: vec![],
            waiting: None,
            welcome: None,
            timed_out: false,
        }
    }
    pub fn xbox_step(&self) -> Option<XboxStep> {
        self.xbox.map(|v| v.0)
    }
    pub(crate) fn retry_xbox(&mut self, now: f64) {
        self.xbox = None;
        self.attempt = None;
        self.timed_out = false;
        self.waiting = Some(now);
    }
    pub fn never_ask(&mut self) {
        self.nobody.may_ask = false
    }
    /// The controllers of the page that lists them.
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
    pub(crate) fn welcoming(&self) -> bool {
        self.welcome.is_some()
    }
    pub(crate) fn waits(&self, _now: f64) -> Option<bool> {
        self.waiting.map(|_| self.timed_out)
    }
    /// One or two sentences on what is going on, or what is in the way.
    pub fn status(&self, now: f64) -> String {
        let hint = self.guide.hint(self.bluetooth);
        match self.say(now) {
            Say::Soon(kind, _) => format!("Connecting {}", kind.name()),
            Say::Choose(all) if all.len() == 1 => {
                format!("Found {}. Select below to connect.", all[0].1.name())
            }
            Say::Choose(_) => "Multiple found. Select yours below.".into(),
            Say::Pairing(kind) => format!("Connecting {} · Keep it turned on", kind.name()),
            Say::Failed(kind) => match Method::of(kind) {
                Method::Switch2 => "Couldn’t connect · Turn it off or plug in",
                Method::Xbox => words::XBOX_FAILED,
                Method::PlayStation => "Couldn’t connect · Unplug, then hold PS until off",
                Method::JoyCon => words::HALF_RETRY,
                _ => words::CABLE,
            }
            .into(),
            Say::JustPress(kind) => wake(kind).into(),
            Say::Nothing | Say::Listening => match (hint, self.bluetooth) {
                (_, Bluetooth::On) if self.waiting.is_some() => match self.xbox_step() {
                    _ if self.waits(now) == Some(true) => words::XBOX_FAILED,
                    Some(XboxStep::Asking) => words::XBOX_ASK,
                    Some(XboxStep::Connecting) => "Connecting Xbox · Keep it turned on",
                    _ => words::XBOX_SEARCH,
                },
                (Some(hint), _) => hint,
                (_, Bluetooth::Asking) => "Click Allow for Bluetooth on Mac.",
                (_, Bluetooth::Off) => words::BT_OFF,
                (_, Bluetooth::Denied) => words::BT_DENIED,
                (_, Bluetooth::On) => words::XBOX_SEARCH,
                _ => "",
            }
            .into(),
        }
    }
    /// Whether [`Self::status`] is about something that goes well, or wants a click.
    pub(crate) fn is_getting_on(&self, now: f64) -> bool {
        if self.timed_out {
            return false;
        }
        match self.say(now) {
            Say::Failed(_) => false,
            Say::Nothing => self.bluetooth == Bluetooth::Asking,
            Say::Listening => self.waiting.is_some() || self.guide.hint(self.bluetooth).is_none(),
            _ => true,
        }
    }
    pub(crate) fn stop(&mut self) -> Option<Effect> {
        self.wireless = false;
        self.pending.clear();
        self.heard = Heard::default();
        self.next = None;
        self.attempt = None;
        self.finder.suspend();
        std::mem::take(&mut self.radio).then_some(Effect::StopLooking)
    }
    /// A controller that was not there at the last look. A half that joins its pair counts.
    fn arrived(&mut self) -> Option<Kind> {
        let new = |d: &&DeviceStatus| {
            let before = self.met.iter().find(|(id, _)| *id == d.id);
            before.is_none_or(|(_, kind)| kind.is_sideways() && !d.kind.is_sideways())
        };
        let active = self.finder.active();
        let kind = self
            .there
            .iter()
            .filter(new)
            .filter(|d| {
                active.is_none_or(|spot| {
                    !d.ids.iter().any(|id| Spot::of_address(id).is_some())
                        || d.ids.iter().any(|id| spot.is(id))
                })
            })
            .max_by_key(|d| active.is_some_and(|spot| d.ids.iter().any(|id| spot.is(id))))
            .map(|d| d.kind);
        self.met = self.there.iter().map(|d| (d.id, d.kind)).collect();
        kind
    }
}

impl Room {
    pub fn discovery(&self) -> Option<Discovery> {
        let c = &self.connecting;
        if !c.radio || self.in_game || c.launching || !c.in_front || !c.nobody.may_ask {
            return None;
        }
        let search = c.bluetooth == Bluetooth::On;
        Some(Discovery {
            classic: search && c.finder.wants_search(),
            wireless: search && c.wireless,
        })
    }
    pub(crate) fn finish_pairing_on(&self, page: ScreenPage) -> bool {
        self.connecting.finder.active().is_some()
            && (matches!(page, ScreenPage::More | ScreenPage::Settings)
                || matches!(page, ScreenPage::Chooser(field) if self.is_grid(field)))
    }
    /// A transition, not a poll. Cancel is Failed. Arrival always comes separately from the hub.
    pub fn xbox_event(&mut self, step: XboxStep) {
        let c = &mut self.connecting;
        if self.in_game
            || c.launching
            || !matches!(
                self.page,
                ScreenPage::Connect | ScreenPage::Lobby | ScreenPage::Controls
            )
        {
            return;
        }
        let start = match (c.xbox, step) {
            (Some((XboxStep::Failed, _)), XboxStep::Asking) => return,
            (Some((_, since)), _) => since,
            _ => self.now,
        };
        c.xbox = Some((step, start));
        if c.waiting.is_some() {
            c.waiting = Some(start);
        }
        self.commands.push(Command::Refresh);
    }
    /// The guide opens after four seconds. Keep the lobby visible
    /// until it has a question, a caller, or the player asks for the full guide.
    pub(crate) fn listening(&self) -> bool {
        let c = &self.connecting;
        self.page == ScreenPage::Connect
            && c.nobody.automatic()
            && c.there.is_empty()
            && c.bluetooth == Bluetooth::On
            && matches!(c.guide.stage(), Stage::Choose)
            && !matches!(c.say(self.now), Say::Choose(_) | Say::Soon(..))
    }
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
        let finish_only = self.finish_pairing_on(self.page);
        let guide_is_open = matches!(self.page, ScreenPage::Connect);
        let shown = |c: &Connecting| {
            let line = (c.status(seconds), c.callers(seconds));
            (c.guide.stage().clone(), c.bluetooth, line, c.waits(seconds))
        };
        // Capture the reason for opening before the guide processes arrival.
        // A chosen method owns its own greeting.
        let automatic = self.page == ScreenPage::Connect
            && self.connecting.nobody.automatic()
            && matches!(
                self.connecting.guide.stage(),
                Stage::Choose | Stage::Found { .. } | Stage::Joined { .. }
            )
            && self.connecting.waiting.is_none();
        let at = self.current();
        let c = &mut self.connecting;
        let before = guide_is_open.then(|| shown(c));
        let asked = c.bluetooth;
        let old_cards = std::mem::take(&mut c.pending);
        (c.there, c.bluetooth) = (there, bluetooth);
        if let Some(heard) = c.next.take() {
            c.heard = heard
        }
        let mut effects = c.guide.update(now, &c.there);
        // Start the return timer on a complete controller, never on the first Joy-Con.
        // A new selection or a disconnect cancels it.
        let welcomed = match *c.guide.stage() {
            Stage::Found { id, kind }
                if guide_is_open && !kind.is_sideways() && self.party.seats.len() < 4 =>
            {
                Some(id)
            }
            Stage::Joined { id, kind, .. } if guide_is_open && !kind.is_sideways() => Some(id),
            _ => None,
        };
        // The guide can resume its instructions before a second pairing
        // finishes. The first welcome still owns the return unless cancelled.
        c.welcome = match welcomed {
            Some(id) => Some(
                c.welcome
                    .filter(|&(old, _)| old == id)
                    .unwrap_or((id, seconds)),
            ),
            None if guide_is_open
                && matches!(c.guide.stage(), Stage::Choose | Stage::Connect { .. }) =>
            {
                c.welcome
                    .filter(|(id, _)| c.there.iter().any(|d| d.id == *id && !d.kind.is_sideways()))
            }
            None => None,
        };
        let returning = c.welcome.is_some_and(|(_, t)| seconds - t >= 2.5);

        let (failed, arrived) = (c.finder.failed(), c.arrived());
        let xbox = |stage: &Stage| {
            matches!(
                stage,
                Stage::Connect {
                    method: Method::Xbox,
                    ..
                }
            )
        };
        if arrived == Some(Kind::Xbox) || !xbox(c.guide.stage()) {
            c.waiting = None
        }
        if arrived == Some(Kind::Xbox) || self.in_game || c.launching {
            c.xbox = None;
        } else if let Some((step, start)) = &mut c.xbox
            && seconds - *start >= LATE
        {
            *step = XboxStep::Failed;
        }
        c.timed_out = c.waiting.is_some_and(|t| seconds - t >= LATE)
            || c.xbox_step() == Some(XboxStep::Failed);
        let on_page = matches!(
            self.page,
            ScreenPage::Lobby | ScreenPage::Controls | ScreenPage::Connect
        );
        let open = (on_page || finish_only)
            && !self.in_game
            && !c.launching
            && c.nobody.may_ask
            && c.in_front;
        let listen = open
            && (bluetooth == Bluetooth::On
                || ((guide_is_open || !self.party.seats.is_empty())
                    && matches!(bluetooth, Bluetooth::Asking | Bluetooth::Unknown)));
        if listen && !c.radio {
            effects.push(Effect::Listen);
            c.radio = true;
        }
        if !listen && c.radio {
            effects.extend(c.stop());
        }
        let enabled = open && bluetooth == Bluetooth::On;
        effects.extend(c.finder.update(&Look {
            now,
            open: enabled,
            finish_only,
            seen: c.in_front,
            alone: c.there.iter().all(|d| d.kind.is_sideways()),
            bluetooth,
            heard: &c.heard,
            arrived,
        }));
        if finish_only && c.finder.active().is_none() {
            effects.extend(c.stop());
        }
        if enabled && !finish_only {
            c.pending = c
                .finder
                .pending(&c.heard)
                .into_iter()
                .filter(|(spot, _, _)| !c.there.iter().any(|d| d.ids.iter().any(|id| spot.is(id))))
                .map(|(spot, kind, failed)| Pending {
                    spot: Some(spot),
                    kind,
                    step: if failed {
                        XboxStep::Failed
                    } else {
                        XboxStep::Connecting
                    },
                })
                .collect();
        }
        if on_page && let Some(step) = c.xbox_step() {
            c.pending.insert(
                0,
                Pending {
                    spot: None,
                    kind: Kind::Xbox,
                    step,
                },
            );
            c.pending.truncate(4);
        }
        // One public discovery request per visit or deliberate retry. Never
        // infer a device from a request or its completion.
        let since = *c.attempt.get_or_insert(seconds);
        let budget = if self.party.seats.is_empty() {
            LATE
        } else {
            3.
        };
        let wireless = enabled
            && !finish_only
            && c.classic
            && c.xbox.is_none()
            && seconds - since < budget
            && c.finder.active().is_none()
            && arrived != Some(Kind::Xbox);
        if c.wireless != wireless {
            c.wireless = wireless;
            effects.insert(
                usize::from(matches!(effects.first(), Some(Effect::Listen))),
                Effect::Wireless(wireless),
            );
        }
        if !enabled {
            c.attempt = None;
        }
        if arrived == Some(Kind::Xbox) || c.finder.active().is_some() {
            c.attempt = Some(seconds - LATE);
        }
        // What did not work goes on at the steps for its kind, where the way that is left stands.
        if let (None, Some(_), Say::Failed(kind)) = (failed, c.finder.failed(), c.say(seconds))
            && matches!(c.guide.stage(), Stage::Choose | Stage::Connect { .. })
            && (!c.nobody.automatic() || Method::of(kind) == Method::Switch2)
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
        let changed = old_cards != c.pending
            || match before {
                Some(before) => before != shown(c),
                None => {
                    matches!(self.page, ScreenPage::Setup | ScreenPage::Lobby)
                        && asked != c.bluetooth
                }
            };
        let whole = c
            .there
            .iter()
            .any(|d| d.player.is_some() && !d.kind.is_sideways());
        if (returning
            && c.finder.active().is_none()
            && !matches!(c.xbox_step(), Some(XboxStep::Connecting | XboxStep::Asking))
            || automatic && whole)
            && c.in_front
            && !matches!(bluetooth, Bluetooth::Asking | Bluetooth::Unknown)
            && !matches!(c.say(seconds), Say::Choose(_) | Say::Soon(..))
            && !matches!(c.say(seconds), Say::Failed(kind) | Say::Pairing(kind) if Method::of(kind) == Method::Switch2)
        {
            // Input discovery can finish tracking the first press in the background.
            // The card is already live, with no interstitial greeting or input gate.
            self.page = ScreenPage::Lobby;
            self.hover = None;
            self.cursor = 0;
            self.focus = Zone::Play;
        }
        let returned = (automatic || returning) && self.page == ScreenPage::Lobby;
        if self.page == ScreenPage::Lobby
            && c.guide.is_open()
            && (!whole || !self.party.seats.is_empty())
        {
            self.guide_event(Event::Close);
        }
        self.look_after_nobody() || changed || returned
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
            Some(Step::Connect)
                if matches!(
                    c.bluetooth,
                    Bluetooth::Off | Bluetooth::Denied | Bluetooth::NotPossible
                ) =>
            {
                return false;
            }
            Some(Step::Connect) => self.act(Zone::Connect),
            Some(Step::Lobby) => self.open(ScreenPage::Lobby),
        }
        true
    }
    pub(crate) fn guide_event(&mut self, event: Event) {
        let now = self.guide_clock();
        let c = &mut self.connecting;
        c.welcome = None;
        let mut effects = c.guide.event(event, now, &c.there);
        if matches!(
            c.guide.stage(),
            Stage::Connect {
                method: Method::Xbox,
                ..
            }
        ) {
            if c.xbox_step() != Some(XboxStep::Asking) {
                c.retry_xbox(self.now);
            } else {
                c.waiting = c.xbox.map(|(_, since)| since);
            }
        } else {
            c.waiting = None;
        }
        effects.retain(|effect| match effect {
            Effect::Listen => {
                c.in_front && c.nobody.may_ask && !std::mem::replace(&mut c.radio, true)
            }
            Effect::StopLooking => false,
            _ => true,
        });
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
        if self.connecting.waits(self.now) == Some(true)
            && self.connecting.bluetooth == Bluetooth::On
        {
            all.push(Zone::RetryXbox)
        }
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
}
