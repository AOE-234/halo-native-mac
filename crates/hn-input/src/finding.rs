//! What Bluetooth hears while somebody connects a controller, and what is done about it. Decisions only: no Apple type,
//! no clock and no device in here. [`mac`](crate::mac) listens and pairs, [`Native::carry_out`](crate::Native::carry_out)
//! does what is asked for.
//!
//! The rules, which nothing may loosen:
//! * Only a game controller, by its class **and** its name. Somebody's headphones or keyboard is never even listed.
//! * One that this Mac knows already is never paired again: that could replace a key that works.
//! * Classic game controllers in pairing mode opt in, one at a time. Switch 2 keeps its own consent rules.
//! * Each once. After a failure a person has to ask for another try.
//! * Only while the page is open and can be seen: not behind another app, and never during a match.
use crate::{
    Family, Kind,
    pairing::{Bluetooth, Effect, Method},
};
use std::time::Duration;

pub const PAIRS_CLASSIC: bool = true;

/// The ongoing searches, independent of the reader that happens to own them.
/// A missing reader is idle. Pair and Call are one-shot orders and never replayed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    pub classic: bool,
    pub wireless: bool,
}

impl Discovery {
    pub fn reconcile(self, running: Option<Self>, in_front: bool) -> Vec<Effect> {
        let mut changes = Vec::new();
        if !in_front {
            if running.is_some() {
                changes.push(Effect::StopLooking);
            }
            return changes;
        }
        if running.is_none() {
            changes.push(Effect::Listen);
        }
        let current = running.unwrap_or_default();
        if self.classic != current.classic {
            changes.push(if self.classic {
                Effect::Search
            } else {
                Effect::StopSearch
            });
        }
        if self.wireless != current.wireless {
            changes.push(Effect::Wireless(self.wireless));
        }
        changes
    }
}

/// One device: by its Bluetooth address, or a Switch 2 controller by macOS's own name for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot(u64);
impl Spot {
    pub const fn new(n: u64) -> Self {
        Self(n)
    }
    /// From `aa-bb-cc-dd-ee-ff`, as macOS writes it.
    pub fn of_address(text: &str) -> Option<Self> {
        let mut parts = text.split(['-', ':']);
        let mut sum = 0;
        for _ in 0..6 {
            sum = sum << 8 | u64::from(u8::from_str_radix(parts.next()?, 16).ok()?);
        }
        (parts.next().is_none() && sum != 0).then_some(Self(sum))
    }
    /// Whether one of [`DeviceInfo::ids`](crate::DeviceInfo::ids) is this address, however it is written.
    pub fn is(self, id: &str) -> bool {
        let digits: String = id.chars().filter(|c| !matches!(c, '-' | ':')).collect();
        digits.len() == 12 && u64::from_str_radix(&digits, 16) == Ok(self.0)
    }
}

/// The kind behind a name that a controller gives itself over the air. `None` for every name that is not known: such a
/// device is left to macOS's own settings.
fn kind_of(name: &str) -> Option<Kind> {
    let name = name.trim().to_lowercase();
    Some(match &*name {
        // A DualShock 4 says no more than that.
        "wireless controller" => Kind::DualShock4,
        "dualsense wireless controller" | "dualsense edge wireless controller" => Kind::DualSense,
        "pro controller" => Kind::SwitchPro,
        "joy-con (l)" => Kind::JoyConLeft,
        "joy-con (r)" => Kind::JoyConRight,
        "xbox wireless controller" | "xbox elite wireless controller" => Kind::Xbox,
        _ if name.starts_with("8bitdo ") || name.starts_with("horipad") => Kind::Generic,
        _ => return None,
    })
}
/// Bluetooth's class of device: a peripheral, a joystick or gamepad, and neither a keyboard nor a mouse as well.
fn is_gamepad(class: u32) -> bool {
    let (major, minor) = (class >> 8 & 0x1f, class >> 2 & 0x3f);
    major == 5 && matches!(minor, 1 | 2)
}
/// What this device is, if it may be paired: both its class and its name have to say controller.
pub fn controller(name: &str, class: u32) -> Option<Kind> {
    kind_of(name).filter(|_| is_gamepad(class))
}
/// The same for the list of what macOS knows. It has forgotten the class of some.
pub fn listed_controller(name: &str, class: u32) -> Option<Kind> {
    kind_of(name).filter(|_| class == 0 || is_gamepad(class))
}

/// A controller that is calling now, because somebody holds its button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub spot: Spot,
    pub kind: Kind,
    /// This Mac has it in its list already.
    pub known: bool,
}
/// A controller in the Mac's own list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub spot: Spot,
    pub name: String,
    pub kind: Kind,
    pub connected: bool,
}
/// How the pairing that was asked for last stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pair {
    #[default]
    None,
    Busy,
    /// The two know each other. The controller itself comes a moment later.
    Made,
    Failed,
}
/// All of it, as [`Native::air`](crate::Native::air) gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub callers: Vec<Caller>,
    pub pair: Pair,
    pub listed: Vec<Listed>,
}

/// macOS searches in rounds of some seconds. Whoever was not heard for one whole round has stopped calling.
#[derive(Clone, Debug, Default)]
pub struct Rounds {
    now: Vec<Caller>,
    before: Vec<Caller>,
}
impl Rounds {
    pub fn begin(&mut self) {
        self.before = std::mem::take(&mut self.now);
    }
    /// `name` can come later than the device itself. Without one it is nobody yet.
    pub fn hear(&mut self, spot: Spot, name: &str, class: u32, known: bool) {
        let Some(kind) = controller(name, class) else {
            return;
        };
        self.now.retain(|c| c.spot != spot);
        self.now.push(Caller { spot, kind, known });
    }
    /// It has been paired, so it is not calling any more. A round from before would name it for some seconds yet.
    pub fn paired(&mut self, spot: Spot) {
        self.now.retain(|c| c.spot != spot);
        self.before.retain(|c| c.spot != spot);
    }
    pub fn callers(&self) -> Vec<Caller> {
        let gone = |c: &&Caller| self.now.iter().all(|n| n.spot != c.spot);
        let before = self.before.iter().filter(gone);
        self.now.iter().chain(before).cloned().collect()
    }
}

/// So long its name stands on the screen before it is paired by itself. Longer than a round of the search, so that a second
/// one has been heard by then.
pub const NAMED: Duration = Duration::from_secs(8);
/// After that it counts as failed.
pub const PATIENCE: Duration = Duration::from_secs(30);
/// macOS's no is not believed at once: some controllers are said to connect all the same.
const GRACE: Duration = Duration::from_secs(4);
/// One that was paired and does not come is called once, after this long.
const CALL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
enum Phase {
    #[default]
    Quiet,
    Named(Caller, Duration),
    Pairing(Caller, Duration),
    Failed(Caller),
    /// Paired, but it did not come.
    Asleep(Kind),
}

/// What the page has to say about it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    /// Nothing is listened for: Bluetooth is off, or not allowed.
    Nothing,
    Listening,
    /// It is paired by itself in so many seconds.
    Soon(Kind, u64),
    /// These are calling, and somebody has to choose, or let go of the others.
    Choose(Vec<(Spot, Kind)>),
    Pairing(Kind),
    /// It did not work. A press may try [`Finder::failed`] once more.
    Failed(Kind),
    /// It is in the Mac's list already: its button brings it.
    JustPress(Kind),
}

#[derive(Clone, Debug)]
pub struct Finder {
    /// [`PAIRS_CLASSIC`]. The tests go through both.
    classic: bool,
    phase: Phase,
    searching: bool,
    tried: Vec<Spot>,
    retryable: Vec<Caller>,
    // A reset of the radio is not evidence that a controller left pairing mode.
    interrupted: bool,
    chosen: Option<Spot>,
    /// Since when macOS has said how the pairing went.
    told: Option<Duration>,
    called: bool,
}
impl Default for Finder {
    fn default() -> Self {
        Self::new(PAIRS_CLASSIC)
    }
}

/// One look, some times a second.
pub struct Look<'a> {
    pub now: Duration,
    /// The page is open, and nobody is in a match.
    pub open: bool,
    /// Halo is in front, so what the page says can be read.
    pub seen: bool,
    /// Finish the current pairing without starting another one or resuming discovery.
    pub finish_only: bool,
    /// Nobody has a controller to choose with.
    pub alone: bool,
    pub bluetooth: Bluetooth,
    pub heard: &'a Heard,
    /// A controller that was not there at the last look.
    pub arrived: Option<Kind>,
}

fn alike(a: Kind, b: Kind) -> bool {
    a == b || a.family() == b.family() || b.family() == Family::Generic
}

impl Finder {
    pub fn new(classic: bool) -> Self {
        Self {
            classic,
            phase: Phase::Quiet,
            searching: false,
            tried: vec![],
            retryable: vec![],
            interrupted: false,
            chosen: None,
            told: None,
            called: false,
        }
    }
    /// Those that may be paired: new here, and of a kind that this app pairs.
    fn new_ones<'a>(&self, heard: &'a Heard) -> Vec<&'a Caller> {
        let classic = self.classic;
        let ours = |c: &&Caller| {
            !c.known
                && !heard.listed.iter().any(|d| d.spot == c.spot)
                && (classic || Method::of(c.kind) == Method::Switch2)
        };
        heard.callers.iter().filter(ours).collect()
    }
    /// The other kinds are searched for in rounds. Switch 2 controllers are heard without that.
    fn turn(&mut self, on: bool) -> Option<Effect> {
        if std::mem::replace(&mut self.searching, on) == on || !self.classic {
            return None;
        }
        Some(if on {
            Effect::Search
        } else {
            Effect::StopSearch
        })
    }
    /// A person picks this one, or asks for another try with it.
    pub fn choose(&mut self, spot: Spot) {
        self.chosen = Some(spot);
    }
    /// The one that could not be paired.
    pub fn failed(&self) -> Option<Spot> {
        match &self.phase {
            Phase::Failed(who) => Some(who.spot),
            _ => None,
        }
    }

    /// Nothing here occupies a player slot. Only the normal input hub can do that.
    pub fn pending(&self, heard: &Heard) -> Vec<(Spot, Kind, bool)> {
        let mut cards = vec![];
        if let Phase::Pairing(c, _) = &self.phase {
            cards.push((c.spot, c.kind, false));
        }
        for c in self
            .retryable
            .iter()
            .chain(heard.callers.iter().filter(|c| {
                self.classic
                    && !c.known
                    && Method::of(c.kind) != Method::Switch2
                    && !self.tried.contains(&c.spot)
            }))
        {
            if heard
                .callers
                .iter()
                .any(|heard| heard.spot == c.spot && !heard.known)
                && !cards.iter().any(|a| a.0 == c.spot)
                && !heard.listed.iter().any(|d| d.spot == c.spot)
            {
                cards.push((c.spot, c.kind, self.tried.contains(&c.spot)));
            }
        }
        cards
    }
    pub fn suspend(&mut self) {
        if let Phase::Pairing(who, _) = &self.phase
            && !self.retryable.contains(who)
        {
            self.retryable.push(who.clone());
        }
        self.phase = Phase::Quiet;
        self.chosen = None;
        self.interrupted = true;
        self.searching = false;
    }
    pub fn wants_search(&self) -> bool {
        self.classic && self.searching
    }
    pub fn active(&self) -> Option<Spot> {
        match &self.phase {
            Phase::Pairing(c, _) => Some(c.spot),
            _ => None,
        }
    }
    pub fn update(&mut self, look: &Look) -> Vec<Effect> {
        let mut effects = vec![];
        let ears = look.open && look.bluetooth == Bluetooth::On;
        if !look.open || !look.seen {
            if matches!(self.phase, Phase::Pairing(..)) {
                effects.push(Effect::GiveUp)
            }
            effects.extend(self.turn(false));
            self.suspend();
            return effects;
        }
        if ears && self.searching && !self.interrupted {
            // Rounds keeps an address until it misses a complete inquiry. A failed
            // device seen again after that is a new request, not a timer retry.
            self.retryable.retain(|c| {
                if look
                    .heard
                    .callers
                    .iter()
                    .any(|d| d.spot == c.spot && !d.known)
                {
                    return true;
                }
                // Switch 2 still needs a deliberate choice after an interruption.
                if Method::of(c.kind) != Method::Switch2 {
                    self.tried.retain(|spot| *spot != c.spot);
                }
                false
            });
        }
        if let Phase::Failed(who) = &self.phase
            && !self.tried.contains(&who.spot)
        {
            self.phase = Phase::Quiet;
        }
        if !look.heard.callers.is_empty() {
            self.interrupted = false;
        }
        let came = |kind| look.arrived.is_some_and(|new| alike(kind, new));
        match std::mem::take(&mut self.phase) {
            Phase::Pairing(who, _) if came(who.kind) => {
                if look.heard.pair == Pair::Busy {
                    effects.push(Effect::GiveUp);
                }
            }
            Phase::Pairing(who, since) => {
                let over = look.now.saturating_sub(since) >= PATIENCE;
                let told = match look.heard.pair {
                    Pair::Made | Pair::Failed => *self.told.get_or_insert(look.now),
                    _ => look.now,
                };
                let waited = look.now.saturating_sub(told);
                self.phase = match look.heard.pair {
                    Pair::Made if over || !ears => Phase::Asleep(who.kind),
                    Pair::Made if waited >= CALL && !self.called => {
                        self.called = true;
                        self.phase = Phase::Pairing(who, since);
                        return vec![Effect::Call];
                    }
                    Pair::Failed if waited >= GRACE => Phase::Failed(who),
                    _ if over || !ears => {
                        effects.push(Effect::GiveUp);
                        Phase::Failed(who)
                    }
                    _ => {
                        self.phase = Phase::Pairing(who, since);
                        return effects;
                    }
                };
            }
            Phase::Failed(_) | Phase::Asleep(_) | Phase::Named(..) if look.arrived.is_some() => {}
            other => self.phase = other,
        }
        if let Phase::Failed(who) = &self.phase
            && Method::of(who.kind) != Method::Switch2
            && self.tried.contains(&who.spot)
            && !self.retryable.contains(who)
        {
            self.retryable.push(who.clone());
        }
        let search = ears && !look.finish_only;
        effects.extend(self.turn(search));
        if !search {
            if matches!(self.phase, Phase::Named(..)) {
                self.phase = Phase::Quiet
            }
            self.chosen = None;
            return effects;
        }
        let new = self.new_ones(look.heard);
        let chosen = self.chosen.take();
        let chosen = chosen.and_then(|spot| new.iter().find(|c| c.spot == spot));
        let automatic = new
            .iter()
            .copied()
            .find(|c| Method::of(c.kind) != Method::Switch2 && !self.tried.contains(&c.spot));
        let alone = match new[..] {
            [one] if look.alone && !self.tried.contains(&one.spot) => Some(one),
            _ => None,
        };
        let ready = match (&self.phase, alone) {
            (Phase::Named(who, since), Some(one)) if who.spot == one.spot => {
                look.now.saturating_sub(*since) >= NAMED
            }
            (_, Some(one)) => {
                self.phase = Phase::Named(one.clone(), look.now);
                false
            }
            (Phase::Named(..), None) => {
                self.phase = Phase::Quiet;
                false
            }
            _ => false,
        };
        if let Some(who) = chosen.copied().or(automatic).or(alone.filter(|_| ready)) {
            self.tried.retain(|s| *s != who.spot);
            self.retryable.retain(|c| c.spot != who.spot);
            self.tried.push(who.spot);
            self.phase = Phase::Pairing(who.clone(), look.now);
            (self.told, self.called) = (None, false);
            // Both at once disturb each other.
            effects.extend(self.turn(false));
            effects.push(Effect::Pair(who.spot));
        }
        effects
    }

    pub fn say(&self, heard: &Heard, now: Duration) -> Say {
        let new = self.new_ones(heard);
        let new: Vec<_> = new.iter().map(|c| (c.spot, c.kind)).collect();
        match &self.phase {
            Phase::Pairing(who, _) => Say::Pairing(who.kind),
            Phase::Named(who, since) => {
                let left = NAMED.saturating_sub(now.saturating_sub(*since));
                Say::Soon(who.kind, left.as_secs_f64().ceil() as u64)
            }
            _ if !self.searching => match &self.phase {
                Phase::Failed(who) => Say::Failed(who.kind),
                _ => Say::Nothing,
            },
            _ if new.len() > 1 && !matches!(self.phase, Phase::Failed(_)) => Say::Choose(new),
            Phase::Failed(who) => Say::Failed(who.kind),
            Phase::Asleep(kind) => Say::JustPress(*kind),
            _ if !new.is_empty() => Say::Choose(new),
            Phase::Quiet => match heard.callers.iter().find(|c| c.known) {
                Some(c) => Say::JustPress(c.kind),
                None => Say::Listening,
            },
        }
    }
}

#[cfg(test)]
mod tests;
