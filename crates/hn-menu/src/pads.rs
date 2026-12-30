//! Who plays with which controller, what a press means in the menu, and what a player's settings make of it in the game.
//! Ported from Halo Couch's `lobby/src/seats.rs`. A controller arrives as `hn-abi`'s [`PadState`] with its name.
//! Pairing, Joy-Con halves and pads without a known layout are hn-input's and macOS's business now, so those parts
//! were left behind. What is printed on a button comes from hn-input too.
use crate::PadStyle;
use hn_abi::services::PadState;
use hn_input::{Control as Button, Family as Make, Kind};

/// Buttons by their place on the controller, whatever is printed on them. The bits are XInput's.
pub struct Control;
impl Control {
    pub const UP: u16 = 0x0001;
    pub const DOWN: u16 = 0x0002;
    pub const LEFT: u16 = 0x0004;
    pub const RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const VIEW: u16 = 0x0020;
    pub const LEFT_CLICK: u16 = 0x0040;
    pub const RIGHT_CLICK: u16 = 0x0080;
    pub const LB: u16 = 0x0100;
    pub const RB: u16 = 0x0200;
    pub const SOUTH: u16 = 0x1000;
    pub const EAST: u16 = 0x2000;
    pub const WEST: u16 = 0x4000;
    pub const NORTH: u16 = 0x8000;
    pub const FACE: u16 = Self::SOUTH | Self::EAST | Self::WEST | Self::NORTH;
    pub const JOIN: u16 = Self::FACE
        | Self::START
        | Self::DIRECTIONS
        | Self::LB
        | Self::RB
        | Self::LEFT_CLICK
        | Self::RIGHT_CLICK;
    pub const EXIT: u16 = Self::VIEW | Self::START;
    pub const DIRECTIONS: u16 = Self::UP | Self::DOWN | Self::LEFT | Self::RIGHT;
    /// What the game may see. Start is ours: it opens the match menu.
    pub const GAMEPLAY: [u16; 13] = [
        Self::SOUTH,
        Self::EAST,
        Self::WEST,
        Self::NORTH,
        Self::LEFT_CLICK,
        Self::RIGHT_CLICK,
        Self::LB,
        Self::RB,
        Self::UP,
        Self::DOWN,
        Self::LEFT,
        Self::RIGHT,
        Self::VIEW,
    ];
}

/// A tap stays visible this long, so that one between two game steps is not lost. hn-input keeps a controller's own
/// buttons as long; here it is for those that a player's settings move somewhere else.
const TAP: f64 = 0.021;
/// The games zoom like this: a press shorter than about a third of a second steps the scope on, from out to closer, to
/// closest where a weapon has that, and out again. A longer one lets go of the scope when it ends. So a press of the
/// trigger is made at least this long, or a quick pull would leave the scope in and the next pull would take it out.
/// Measured in all seven games: 20 of 60 steps are long enough everywhere (work/reports/96).
const SCOPE: f64 = 0.4;
/// Between two presses of the zoom button, and how long a quick one lasts.
const SCOPE_GAP: f64 = 0.07;
const SCOPE_TAP: f64 = 0.09;
/// The games count steps, not seconds. While the match hangs there are none, so at most this much passes for the
/// scope between two looks at a controller.
const SCOPE_STEP: f64 = 0.05;
/// Whatever cannot be taken back is held this long: leaving a seat, ending the match, quitting.
pub const HOLD: f64 = 0.8;
/// The chord that ends a match from anywhere takes longer, because it can be pressed in the middle of a fight.
const END: f64 = 2.;

/// How a controller that lacks a button still reaches it: this way on the direction pad, and then the left trigger. It
/// lasts until the trigger is let go of, so the thumb can go back to the stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StandIn {
    button: Button,
    way: Button,
}
const STAND_INS: [StandIn; 3] = [
    // The usual settings make a grenade of it.
    StandIn {
        button: Button::RightStick,
        way: Button::Left,
    },
    // Crouch.
    StandIn {
        button: Button::LeftStick,
        way: Button::Down,
    },
    // The scores.
    StandIn {
        button: Button::View,
        way: Button::Right,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Xbox,
    Sony,
    Nintendo,
    Other,
}

/// How full a controller's battery is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charge {
    /// 0 to 100.
    pub percent: u8,
    pub charging: bool,
}
impl Charge {
    /// It will not last the evening.
    pub fn is_low(self) -> bool {
        self.percent <= 15 && !self.charging
    }
}

/// One controller as it is now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    /// Its place in hn-input, 0 to 3: the number to ask `InputHost::pad` for.
    pub place: usize,
    /// A reader that waits for a press before assigning a place saw this press down.
    pub admitted_by_press: bool,
    /// The name macOS gives it.
    pub name: String,
    /// Which one it is of those with the same name, in the order they connected.
    pub twin: usize,
    /// What it is. `None`: its name has to tell.
    pub kind: Option<Kind>,
    /// What tells it from every other one, where it says so: [`hn_input::DeviceInfo::ids`].
    pub ids: Vec<String>,
    /// `None` with a cable, and for one that does not tell.
    pub battery: Option<Charge>,
    pub pad: PadState,
}

/// What is printed on a controller, for the words on the screen.
pub trait PadLabels {
    fn family(&self) -> Family;
    fn confirm(&self) -> u16;
    fn cancel(&self) -> u16;
    fn menu_name(&self) -> &'static str;
    fn view_name(&self) -> &'static str;
    fn confirm_name(&self) -> &'static str;
    fn cancel_name(&self) -> &'static str;
    fn short_name(&self) -> String;
    fn nav_buttons(&self) -> u16;
}

impl Device {
    // Keep physical edges separate from navigation synthesized by the left stick.
    fn join_buttons(&self) -> u32 {
        u32::from(self.pad.buttons & Control::JOIN)
            | (u32::from(self.pad.left_trigger >= 64) << 16)
            | (u32::from(self.pad.right_trigger >= 64) << 17)
    }
    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or_else(|| Kind::from_name(&self.name))
    }
    /// One Joy-Con alone. It has one stick and no triggers, so nobody can aim and fire with it.
    pub fn is_half(&self) -> bool {
        self.kind().is_sideways()
    }
    /// Everything about it that a page shows. A stick at rest trembles, which is not worth painting a page for: `fine`
    /// is for the pages that draw the sticks themselves, and even there only steps that can be seen count.
    pub fn looks_like(&self, other: &Self, fine: bool) -> bool {
        let steps = |d: &Self| {
            let p = d.pad;
            let sticks = [p.left_x, p.left_y, p.right_x, p.right_y].map(|v| v / 1024);
            (sticks, [p.left_trigger / 8, p.right_trigger / 8])
        };
        (self.place, self.twin, self.kind, self.battery)
            == (other.place, other.twin, other.kind, other.battery)
            && self.name == other.name
            && self.nav_buttons() == other.nav_buttons()
            && (!fine || steps(self) == steps(other))
    }
    /// What is printed on a button, for a hint on the screen. `None` when it has no such button.
    pub fn printed(&self, button: Button) -> Option<&'static str> {
        let glyph = self.kind().glyph(button)?;
        // An arrow would be taken for the direction pad.
        Some(match glyph.spoken {
            "the bottom button" => "Bottom",
            "the right button" => "Right",
            "the left button" => "Left",
            "the top button" => "Top",
            // The menu's typefaces have no heavy cross.
            "Cross" => "×",
            _ => glyph.label,
        })
    }
    /// What to press for a button that it has not got, such as `← + L`. `None` when it has it, or cannot do without.
    /// `trigger`: what this player's left trigger is.
    pub fn stand_in(&self, button: Button, trigger: Button) -> Option<String> {
        let kind = self.kind();
        if self.is_half() || kind.glyph(button).is_some() {
            return None;
        }
        let way = STAND_INS.iter().find(|s| s.button == button)?.way;
        let (way, trigger) = (kind.glyph(way)?.label, self.printed(trigger)?);
        Some(format!("{way} + {trigger}"))
    }
}

impl PadLabels for Device {
    fn family(&self) -> Family {
        match self.kind().family() {
            Make::Xbox => Family::Xbox,
            Make::PlayStation => Family::Sony,
            Make::Switch | Make::Switch2 => Family::Nintendo,
            Make::Generic | Make::KeyboardMouse => Family::Other,
        }
    }
    fn confirm(&self) -> u16 {
        // Nintendo prints A on the right.
        self.kind().confirm().bit().unwrap_or(Control::SOUTH)
    }
    fn cancel(&self) -> u16 {
        self.kind().cancel().bit().unwrap_or(Control::EAST)
    }
    fn menu_name(&self) -> &'static str {
        self.printed(Button::Menu).unwrap_or("Menu")
    }
    fn view_name(&self) -> &'static str {
        self.printed(Button::View).unwrap_or("View")
    }
    fn confirm_name(&self) -> &'static str {
        self.printed(self.kind().confirm()).unwrap_or("A")
    }
    fn cancel_name(&self) -> &'static str {
        self.printed(self.kind().cancel()).unwrap_or("B")
    }
    fn short_name(&self) -> String {
        let name = match self.kind() {
            Kind::Generic if !self.name.is_empty() => &self.name,
            kind => kind.name(),
        };
        name.replace(" Controller", "").replace(" controller", "")
    }
    /// The buttons, with the left stick as a direction pad.
    fn nav_buttons(&self) -> u16 {
        const PUSH: i16 = 19005;
        let mut bits = self.pad.buttons;
        let (x, y) = (self.pad.left_x, self.pad.left_y);
        for (pushed, bit) in [
            (x <= -PUSH, Control::LEFT),
            (x >= PUSH, Control::RIGHT),
            (y >= PUSH, Control::UP),
            (y <= -PUSH, Control::DOWN),
        ] {
            if pushed {
                bits |= bit
            }
        }
        bits
    }
}

/// The right stick, pushed far enough to jump to the players.
const FLICK: i16 = 21298;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    Join(usize),
    Leave(usize),
    Lost(usize),
    Recover(usize),
    Menu(usize),
    Back(usize),
    Select(usize),
    West(usize),
    North(usize),
    Stick(usize),
    Move(isize, isize),
    Shoulder(isize),
    Players,
    End,
}

/// What the zoom button does for a player who scopes with the trigger: the scope is in while the trigger is held. Up on
/// the D-pad goes on to the closest view of a sniper rifle. The app cannot see how many views a weapon has: one with a
/// single view goes out at that and comes back with the next pull.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    Out,
    /// One long press.
    In,
    /// That press ends, which takes the scope out, and two quick ones follow.
    GoingCloser,
    /// The button is up here: letting go of a long press would only go back one step.
    Closest,
    /// A long press takes the scope out from there, and leaves it out if the game took it out already.
    Leaving,
}

impl Scope {
    /// When the button goes down, up, down and up on the way to the closest view.
    const CLOSER: [f64; 4] = [
        SCOPE_GAP,
        SCOPE_GAP + SCOPE_TAP,
        2. * SCOPE_GAP + SCOPE_TAP,
        2. * (SCOPE_GAP + SCOPE_TAP),
    ];

    /// The state and its age after a menu, where the game sees every button let go of. Whether a press that ended too soon
    /// by that was a quick or a long one is the game's own to say, so the scope may be in or out. Two quick presses and
    /// a long one take it out from both, with one view and with two.
    fn cut_short(self, age: f64) -> (Self, f64) {
        match self {
            Self::In | Self::Leaving if age < SCOPE => (Self::GoingCloser, 0.),
            Self::GoingCloser if age >= Self::CLOSER[2] => (Self::Closest, 0.),
            Self::GoingCloser if age >= Self::CLOSER[0] => (Self::GoingCloser, Self::CLOSER[1]),
            // A second menu before the first press: still all to do.
            Self::GoingCloser => (Self::GoingCloser, 0.),
            Self::Closest => (Self::Closest, 0.),
            _ => (Self::Out, 0.),
        }
    }

    /// The next state and whether the zoom button is down. `age`: seconds in this state.
    fn next(self, trigger: bool, closer: bool, age: f64) -> (Self, bool) {
        match self {
            Self::Out if trigger && age >= SCOPE_GAP => (Self::In, true),
            Self::Out => (Self::Out, false),
            Self::In if age < SCOPE => (Self::In, true),
            Self::In if !trigger => (Self::Out, false),
            Self::In if closer => (Self::GoingCloser, false),
            Self::In => (Self::In, true),
            Self::GoingCloser if age >= Self::CLOSER[3] => (Self::Closest, false),
            Self::GoingCloser => {
                let [down, up, again, _] = Self::CLOSER;
                let down = (down..up).contains(&age) || age >= again;
                (Self::GoingCloser, down)
            }
            Self::Closest if !trigger && age >= SCOPE_GAP => (Self::Leaving, true),
            Self::Closest => (Self::Closest, false),
            Self::Leaving if age < SCOPE => (Self::Leaving, true),
            Self::Leaving => (Self::Out, false),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Seat {
    pub device: Device,
    pub online: bool,
    pub suppressed: u16,
    /// Each trigger waits for its own release, so one held or worn trigger never blocks the other.
    triggers_ready: [bool; 2],
    /// Triggers standing in for the bumpers, pressed at 70 and let go at 45 of 255.
    trigger_bumpers: [bool; 2],
    /// The way on the direction pad and the button it stands for now: [`STAND_INS`].
    stand_in: Option<(u16, u16)>,
    /// The left trigger was down already, so a way on the direction pad is only that.
    trigger_first: bool,
    /// Whether the trigger counts as pulled for the scope.
    scope_down: bool,
    scope: Scope,
    /// Seconds in that state, and when they were last counted.
    scope_age: f64,
    scope_seen: f64,
    /// Up went to the scope, so the game does not hear of it until it is let go of.
    closer: bool,
    /// Up was pressed in this pull, and its turn has not come yet.
    closer_soon: bool,
    pub combination: Option<f64>,
    pub menu_down: Option<f64>,
    /// A second press of the same Menu button immediately after joining is only an echo.
    joined_with_menu: Option<f64>,
    /// Since when View is held to leave the seat.
    leaving: Option<f64>,
    pub latch: [f64; Control::GAMEPLAY.len()],
    pub held_for_game: u16,
    pub last_buttons: u16,
    pub next_repeat: f64,
    pub await_center: bool,
}

impl Seat {
    pub fn new(device: Device) -> Self {
        Self {
            suppressed: device.pad.buttons,
            last_buttons: device.nav_buttons(),
            device,
            online: true,
            triggers_ready: [false; 2],
            trigger_bumpers: [false; 2],
            stand_in: None,
            trigger_first: false,
            scope_down: false,
            scope: Scope::Out,
            scope_age: SCOPE_GAP,
            scope_seen: 0.,
            closer: false,
            closer_soon: false,
            combination: None,
            menu_down: None,
            joined_with_menu: None,
            leaving: None,
            held_for_game: 0,
            latch: [-10.; Control::GAMEPLAY.len()],
            next_repeat: 0.,
            await_center: false,
        }
    }
    /// Suppress the press that changed screens. Wait for neutral triggers
    /// before accepting them, and for the stick to recenter before navigating.
    pub fn handoff(&mut self) {
        self.suppressed = self.device.pad.buttons;
        self.triggers_ready = [false; 2];
        self.trigger_bumpers = [false; 2];
        self.stand_in = None;
        self.trigger_first = false;
        self.scope_down = false;
        self.closer_soon = false;
        (self.scope, self.scope_age) = self.scope.cut_short(self.scope_age);
        self.last_buttons = self.device.nav_buttons();
        self.await_center = self.last_buttons & Control::DIRECTIONS != 0;
        self.combination = None;
        self.menu_down = None;
        self.leaving = None;
        self.held_for_game = 0;
        self.latch.fill(-10.);
    }
    /// A round dead zone keeps the direction of a push. One per axis would
    /// swallow the smaller half of a diagonal.
    fn stick(x: i16, y: i16, scale: f32, dead: f32) -> (i16, i16) {
        let [x, y] = [x, y].map(|v| f32::from(v) / 32767.);
        let reach = x.hypot(y);
        if reach <= dead {
            return (0, 0);
        }
        let gain = (reach - dead) / ((1. - dead) * reach) * scale;
        let out = |v: f32| ((v * gain).clamp(-1., 1.) * 32767.).round() as i16;
        (out(x), out(y))
    }
    /// What the game gets from this controller now, with the player's settings.
    pub fn route(&mut self, style: &PadStyle, now: f64) -> PadState {
        if !self.online {
            return PadState::default();
        }
        let pad = self.device.pad;
        self.suppressed &= pad.buttons;
        let mut buttons = pad.buttons & !self.suppressed;
        let (mut lx, mut ly, mut rx, mut ry) = (pad.left_x, pad.left_y, pad.right_x, pad.right_y);
        self.triggers_ready[0] |= pad.left_trigger < 31;
        self.triggers_ready[1] |= pad.right_trigger < 51;
        let ready = |i: usize, value: u8| if self.triggers_ready[i] { value } else { 0 };
        let mut lt = ready(0, pad.left_trigger);
        let mut rt = ready(1, pad.right_trigger);
        if style.swap_sticks {
            std::mem::swap(&mut lx, &mut rx);
            std::mem::swap(&mut ly, &mut ry);
        }
        if style.invert {
            ry = ry.saturating_neg()
        }
        if style.swap_shoulders {
            let old = buttons;
            buttons &= !(Control::LB | Control::RB);
            for (down, value, bumper) in [(0, lt, Control::LB), (1, rt, Control::RB)] {
                let down = &mut self.trigger_bumpers[down];
                *down = value > if *down { 45 } else { 70 };
                if *down {
                    buttons |= bumper
                }
            }
            lt = if old & Control::LB == 0 { 0 } else { 255 };
            rt = if old & Control::RB == 0 { 0 } else { 255 };
        }
        if buttons & Control::EXIT == Control::EXIT {
            buttons &= !Control::EXIT
        }
        // Some controllers lack stick clicks and View, and an unknown one can. Keep the chord engaged until trigger release
        // so letting go of the D-pad first never fires a second action.
        if lt <= 20 {
            self.stand_in = None;
        } else if lt > 40
            && !self.trigger_first
            && self.stand_in.is_none()
            && buttons & Control::DIRECTIONS != 0
        {
            let kind = self.device.kind();
            let lacks = |b| kind == Kind::Generic || kind.glyph(b).is_none();
            let bit = |b: Button| b.bit().unwrap_or(0);
            let held = |s: &&StandIn| buttons & bit(s.way) != 0 && lacks(s.button);
            let found = STAND_INS.iter().find(held);
            self.stand_in = found.map(|s| (bit(s.way), bit(s.button)));
        }
        self.trigger_first = lt > if self.trigger_first { 20 } else { 40 };
        if let Some((way, button)) = self.stand_in {
            buttons = (buttons & !way) | button;
            lt = 0;
        }
        let dead = style.dead_zone as f32 / 100.;
        let scale = style.sensitivity as f32 / 100.;
        let (lx, ly) = Self::stick(lx, ly, 1., dead);
        let (rx, ry) = Self::stick(rx, ry, scale, dead);
        let mut packet = PadState {
            left_trigger: lt,
            right_trigger: rt,
            left_x: lx,
            left_y: ly,
            right_x: rx,
            right_y: ry,
            buttons: 0,
        };
        // Keep short taps visible across a simulation step. Longer presses
        // release immediately because the latch starts only on the rising edge.
        for (i, button) in Control::GAMEPLAY.into_iter().enumerate() {
            let down = buttons & button != 0;
            if down && self.held_for_game & button == 0 {
                self.latch[i] = now
            }
            if down || now - self.latch[i] < TAP {
                packet.buttons |= button
            }
        }
        self.held_for_game = buttons;

        // Exchange only the two gameplay bindings, after the existing stick,
        // bumper and accessibility mappings. The press takes effect this tick.
        // Use different squeeze and release thresholds to prevent trigger chatter.
        if let Some((way, _)) = self.stand_in {
            packet.buttons &= !way;
        }
        if !style.classic_scope {
            const THUMB: u16 = Control::RIGHT_CLICK;
            let click = packet.buttons & THUMB != 0;
            self.scope_down = lt > if self.scope_down { 20 } else { 40 };
            let up = packet.buttons & Control::UP != 0;
            let pressed = up && !self.closer;
            self.closer = up && (self.closer || self.scope_down);
            self.closer_soon = self.scope_down && (self.closer_soon || pressed);
            if self.closer {
                packet.buttons &= !Control::UP;
            }
            self.scope_age += (now - self.scope_seen).clamp(0., SCOPE_STEP);
            self.scope_seen = now;
            let (scope, zoom) = self
                .scope
                .next(self.scope_down, self.closer_soon, self.scope_age);
            if scope != self.scope {
                (self.scope, self.scope_age) = (scope, 0.);
                self.closer_soon &= scope != Scope::GoingCloser;
            }
            packet.buttons &= !THUMB;
            if zoom {
                packet.buttons |= THUMB;
            }
            packet.left_trigger = if click { 255 } else { 0 };
        } else {
            self.scope_down = false;
            (self.scope, self.scope_age) = (Scope::Out, SCOPE_GAP);
            (self.closer, self.closer_soon) = (false, false);
        }
        packet
    }
}

/// Keeps the name's memory, because this runs many times a second.
fn update_device(current: &mut Device, incoming: &Device) {
    (current.place, current.twin, current.kind) = (incoming.place, incoming.twin, incoming.kind);
    current.battery = incoming.battery;
    current.admitted_by_press = incoming.admitted_by_press;
    if current.ids != incoming.ids {
        current.ids.clone_from(&incoming.ids)
    }
    if current.name != incoming.name {
        current.name.clone_from(&incoming.name)
    }
    current.pad = incoming.pad;
}

#[derive(Clone, Debug)]
pub struct Party {
    pub seats: Vec<Seat>,
    pub latest: Vec<Device>,
    /// Holding View gives a seat back. Only where the page says so.
    pub may_leave: bool,
    last_join: f64,
    end_latched: bool,
    gate_until: f64,
    open_on_press: bool,
    /// Whose the first `Move`, `Shoulder` or `Players` of the last [`Self::update`] was.
    mover: Option<usize>,
}

impl Default for Party {
    fn default() -> Self {
        Self {
            seats: Vec::with_capacity(4),
            latest: Vec::with_capacity(4),
            may_leave: true,
            last_join: -100.,
            end_latched: false,
            gate_until: -1.,
            open_on_press: false,
            mover: None,
        }
    }
}

impl Party {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn ready(&self) -> bool {
        (1..=4).contains(&self.seats.len()) && self.seats.iter().all(|s| s.online)
    }
    pub fn connected(&self) -> usize {
        self.seats.iter().filter(|s| s.online).count()
    }
    /// Who moved the cursor or turned a page at the last look: those actions do not say it themselves.
    pub fn mover(&self) -> Option<usize> {
        self.mover
    }
    pub fn missing(&self) -> Option<usize> {
        self.seats.iter().position(|s| !s.online)
    }
    pub fn first(&self) -> Option<&Device> {
        self.seats
            .iter()
            .find(|s| s.online)
            .map(|s| &s.device)
            .or_else(|| self.latest.first())
    }
    pub fn settled(&self, t: f64) -> bool {
        self.ready() && t - self.last_join >= 0.90 && t >= self.gate_until
    }
    /// How far the chord that ends the match is held, 0 to 1.
    pub fn hold_fraction(&self, t: f64) -> f64 {
        self.seats
            .iter()
            .filter_map(|s| s.combination)
            .reduce(f64::min)
            .map_or(0., |first| ((t - first) / END).clamp(0., 1.))
    }
    /// How far a player holds View to leave their seat, 0 to 1.
    pub fn leave_fraction(&self, i: usize, t: f64) -> f64 {
        let since = self.seats.get(i).and_then(|s| s.leaving);
        since.map_or(0., |since| ((t - since) / HOLD).clamp(0., 1.))
    }
    /// Whether a player still holds the button that means yes.
    pub fn confirms(&self, i: usize) -> bool {
        self.seats
            .get(i)
            .is_some_and(|s| s.online && s.device.pad.buttons & s.device.confirm() != 0)
    }
    /// Makes every player's number their controller's place in hn-input, so that the lights on it show the right player.
    /// Gives the pairs of places that have to be swapped there too, in this order.
    pub fn settle_places(&mut self) -> Vec<(usize, usize)> {
        let mut swaps = vec![];
        for i in 0..self.seats.len() {
            let from = self.seats[i].device.place;
            if from == i {
                continue;
            }
            let seats = self.seats.iter_mut().map(|s| &mut s.device);
            for d in seats.chain(&mut self.latest) {
                if d.place == i {
                    d.place = from
                } else if d.place == from {
                    d.place = i
                }
            }
            swaps.push((from, i));
        }
        swaps
    }
    pub fn remove(&mut self, i: usize, t: f64) {
        if i < self.seats.len() {
            self.seats.remove(i);
            self.last_join = t
        }
    }
    /// The native pause overlay can open while Start is still down. Other hosts can
    /// keep waiting for the release to distinguish the two-button exit chord.
    pub fn menu_on_press(&mut self) {
        self.open_on_press = true;
    }
    pub fn handoff(&mut self, t: f64) {
        for s in &mut self.seats {
            s.handoff()
        }
        self.gate_until = t;
        self.end_latched = false;
    }

    /// Keep seat numbers stable when a radio link drops. Another controller
    /// can take the disconnected seat without moving anybody else.
    pub fn update(
        &mut self,
        devices: impl AsRef<[Device]>,
        now: f64,
        in_game: bool,
        menu: bool,
        accept: bool,
    ) -> Vec<InputAction> {
        use InputAction::*;
        let devices = devices.as_ref();
        let active = accept && now >= self.gate_until;
        let mut actions = Vec::new();
        let mut any_chord = false;
        self.mover = None;
        for (i, seat) in self.seats.iter_mut().enumerate() {
            let Some(d) = devices.iter().find(|d| d.place == seat.device.place) else {
                if seat.online {
                    seat.online = false;
                    seat.handoff();
                    actions.push(Lost(i));
                }
                continue;
            };
            if !seat.online {
                *seat = Seat::new(d.clone());
                actions.push(Recover(i));
                self.last_join = now;
            } else {
                update_device(&mut seat.device, d);
            }
        }
        let mut joined = false;
        if active {
            for d in devices {
                let previous = self.latest.iter().find(|p| p.place == d.place).map_or_else(
                    || {
                        if d.admitted_by_press {
                            0
                        } else {
                            d.join_buttons()
                        }
                    },
                    Device::join_buttons,
                );
                if self.seats.iter().any(|s| s.device.place == d.place)
                    || d.join_buttons() & !previous == 0
                {
                    continue;
                }
                let mut arriving = Seat::new(d.clone());
                arriving.joined_with_menu = (d.pad.buttons & Control::START != 0).then_some(now);
                if let Some(i) = self.missing() {
                    self.seats[i] = arriving;
                    actions.push(Recover(i));
                } else if !in_game && self.seats.len() < 4 {
                    let index = self.seats.len();
                    self.seats.push(arriving);
                    actions.push(Join(index));
                } else {
                    continue;
                }
                joined = true;
                self.last_join = now;
            }
        }

        let mut leaving = Vec::new();
        let mut moved = false;
        for (i, seat) in self.seats.iter_mut().enumerate().filter(|(_, s)| s.online) {
            let d = &seat.device;
            let bits = d.nav_buttons();
            let pressed = bits & !seat.last_buttons;
            seat.last_buttons = bits;
            seat.suppressed &= bits;
            if in_game && bits & !seat.suppressed & Control::EXIT == Control::EXIT {
                any_chord = true;
                seat.menu_down = None;
                let start = *seat.combination.get_or_insert(now);
                if now - start >= END && !self.end_latched {
                    self.end_latched = true;
                    actions.push(End);
                }
                continue;
            }
            if seat.combination.take().is_some() {
                seat.suppressed |= bits & Control::EXIT;
                seat.menu_down = None;
            }
            if !active || joined {
                if (!active && !in_game) || joined {
                    // Inactive reports consume edges and cannot arm stick repeat.
                    seat.await_center = bits & Control::DIRECTIONS != 0;
                    seat.leaving = None;
                }
                continue;
            }
            if in_game {
                if pressed & Control::START != 0 {
                    if self.open_on_press {
                        actions.push(Menu(i));
                        continue;
                    }
                    seat.menu_down = Some(now)
                }
                if bits & Control::START == 0 && seat.menu_down.take().is_some() {
                    actions.push(Menu(i));
                    continue;
                }
                if !menu {
                    continue;
                }
            } else {
                if pressed & Control::VIEW != 0 && self.may_leave {
                    seat.leaving = Some(now)
                }
                if bits & Control::VIEW == 0 || !self.may_leave {
                    seat.leaving = None
                }
                if seat.leaving.is_some_and(|since| now - since >= HOLD) {
                    leaving.push(i);
                    continue;
                }
                if pressed & Control::START != 0 {
                    if seat
                        .joined_with_menu
                        .is_some_and(|joined| now - joined < 0.9)
                    {
                        continue;
                    }
                    actions.push(Menu(i));
                    continue;
                }
            }
            if !in_game
                && d.pad.right_x > FLICK
                && self
                    .latest
                    .iter()
                    .find(|p| p.place == d.place)
                    .is_some_and(|p| p.pad.right_x <= FLICK)
            {
                actions.push(Players);
                self.mover.get_or_insert(i);
            }
            if !in_game && pressed & Control::RIGHT_CLICK != 0 {
                actions.push(Stick(i));
            }
            if pressed & d.confirm() != 0 {
                actions.push(Select(i))
            }
            if pressed & d.cancel() != 0 {
                actions.push(Back(i))
            }
            if pressed & Control::WEST != 0 {
                actions.push(West(i))
            }
            if pressed & Control::NORTH != 0 {
                actions.push(North(i))
            }
            if pressed & Control::LB != 0 {
                actions.push(Shoulder(-1));
                self.mover.get_or_insert(i);
            }
            if pressed & Control::RB != 0 {
                actions.push(Shoulder(1));
                self.mover.get_or_insert(i);
            }
            let dirs = bits & Control::DIRECTIONS;
            if dirs == 0 {
                seat.await_center = false
            }
            if seat.await_center {
                continue;
            }
            let fresh = pressed & Control::DIRECTIONS != 0;
            if dirs != 0 && !moved && (fresh || now >= seat.next_repeat) {
                let x = isize::from(dirs & Control::RIGHT != 0)
                    - isize::from(dirs & Control::LEFT != 0);
                let y =
                    isize::from(dirs & Control::DOWN != 0) - isize::from(dirs & Control::UP != 0);
                if x != 0 || y != 0 {
                    actions.push(Move(x, y));
                    self.mover.get_or_insert(i);
                    moved = true;
                }
                // Keep the phase when 120 ms falls between two refreshes.
                // After a long stall resume at normal speed, without a burst.
                seat.next_repeat = if fresh {
                    now + 0.36
                } else if now - seat.next_repeat < 0.06 {
                    seat.next_repeat + 0.12
                } else {
                    now + 0.12
                };
            }
        }
        if !any_chord {
            self.end_latched = false
        }
        for i in leaving.into_iter().rev() {
            self.remove(i, now);
            actions.push(Leave(i));
        }
        // Typically four devices or fewer. Reuse the previous poll's storage.
        let common = self.latest.len().min(devices.len());
        self.latest.truncate(common);
        for (current, incoming) in self.latest.iter_mut().zip(devices) {
            update_device(current, incoming)
        }
        self.latest.extend_from_slice(&devices[common..]);
        actions
    }

    pub fn route(
        &mut self,
        output: &mut [PadState],
        styles: &[PadStyle],
        now: f64,
        muted: bool,
    ) -> u32 {
        let mut mask = 0;
        for (i, out) in output.iter_mut().enumerate() {
            *out = PadState::default();
            if muted || i >= 4 {
                continue;
            }
            if let (Some(s), Some(style)) = (self.seats.get_mut(i), styles.get(i))
                && s.online
            {
                mask |= 1u32 << i;
                *out = s.route(style, now);
            }
        }
        mask
    }
}
