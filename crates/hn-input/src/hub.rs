//! Which device plays for which player, and what that player's controller looks like to the game.
use crate::{
    Input, Key, Kind, PLAYERS, RawPad, Tuning,
    keys::Keyboard,
    seating::{Seating, Table, Who},
};
use hn_abi::services::PadState;
use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// One connection of one controller. A controller that comes back gets a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceId(u64);
impl DeviceId {
    /// For the tests of a menu.
    pub fn made_up(n: u64) -> Self {
        Self(n)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    #[default]
    Unknown,
    Usb,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    /// 0 to 1.
    pub level: f32,
    pub charging: bool,
}

/// When a new controller gets a place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Join {
    #[default]
    OnConnect,
    /// At its first press. For devices that only may be controllers: a keyboard's receiver can call itself a gamepad.
    OnPress,
}

/// What a reader knows of a controller when it connects.
#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    pub name: String,
    pub kind: Kind,
    pub transport: Transport,
    /// Addresses or serial numbers it can be known by when it comes back.
    pub ids: Vec<String>,
    pub can_rumble: bool,
    /// Part of each stick's travel in which this controller's sticks may come to rest.
    pub rest: [f32; 2],
    pub join: Join,
}

/// One controller, for a lobby.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceStatus {
    pub id: DeviceId,
    pub name: String,
    pub kind: Kind,
    pub transport: Transport,
    /// What it can be known by in another program, or after it was gone: see [`DeviceInfo::ids`]. Often empty.
    pub ids: Vec<String>,
    pub battery: Option<Battery>,
    /// 0 to 3. `None` while it waits.
    pub player: Option<usize>,
    pub can_rumble: bool,
    /// How often one of its buttons went down.
    pub presses: u32,
    /// The reader withheld this controller until a fresh physical press.
    pub admitted_by_press: bool,
    /// Whether one is down now.
    pub held: bool,
}
impl DeviceStatus {
    /// For the tests of a menu, which have no [`Hub`].
    pub fn made_up() -> Self {
        Self {
            id: DeviceId(0),
            name: String::new(),
            kind: Kind::Generic,
            transport: Transport::Unknown,
            ids: vec![],
            battery: None,
            player: None,
            can_rumble: false,
            presses: 0,
            admitted_by_press: false,
            held: false,
        }
    }
}

/// Which way is down, in g, and how fast a controller turns, in radians a second. Seen from the player: x right, y away,
/// z up. XInput has no such thing, so no engine reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub gravity: [f32; 3],
    pub turning: [f32; 3],
}

/// What became of a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Yes,
    /// It got the controller a place.
    Seated(usize),
    /// It was on its way while the app came to the front or left it, so it may no longer be true. Read the controller
    /// as it is now.
    Stale,
    /// No such controller.
    Unknown,
}

/// A press stays visible this long, so that one that begins and ends between two looks of the game is not lost. The
/// game looks 60 times a second.
pub(crate) const TAP: Duration = Duration::from_millis(21);
/// Beside the buttons: a trigger pulled this far is a press too.
const PULLED: f32 = 0.25;

#[derive(Default)]
struct Taps {
    /// When each button went down, 16 and 17 being the triggers.
    since: [Option<Instant>; 18],
    /// Let go already, but still shown.
    kept: u32,
    pull: [f32; 2],
}
fn pressed(raw: &RawPad) -> u32 {
    u32::from(raw.buttons)
        | u32::from(raw.left_trigger >= PULLED) << 16
        | u32::from(raw.right_trigger >= PULLED) << 17
}
impl Taps {
    /// True when something is kept that has to be let go later.
    fn moved(&mut self, before: &RawPad, now_raw: &RawPad, now: Instant) -> bool {
        let (was, is) = (pressed(before), pressed(now_raw));
        for (bit, since) in self.since.iter_mut().enumerate() {
            let mask = 1 << bit;
            if is & !was & mask != 0 {
                *since = Some(now);
                self.kept &= !mask;
            } else if was & !is & mask != 0 && since.is_some_and(|s| now < s + TAP) {
                self.kept |= mask;
            }
        }
        for (pull, value) in self
            .pull
            .iter_mut()
            .zip([now_raw.left_trigger, now_raw.right_trigger])
        {
            if value >= PULLED {
                *pull = value;
            }
        }
        self.kept != 0
    }
    /// True while something is still kept.
    fn let_go(&mut self, now: Instant) -> bool {
        for (bit, since) in self.since.iter().enumerate() {
            if since.is_none_or(|s| now >= s + TAP) {
                self.kept &= !(1 << bit);
            }
        }
        self.kept != 0
    }
    fn show(&self, mut raw: RawPad) -> RawPad {
        raw.buttons |= self.kept as u16;
        if self.kept & 1 << 16 != 0 {
            raw.left_trigger = raw.left_trigger.max(self.pull[0]);
        }
        if self.kept & 1 << 17 != 0 {
            raw.right_trigger = raw.right_trigger.max(self.pull[1]);
        }
        raw
    }
}

struct Device {
    id: DeviceId,
    info: DeviceInfo,
    /// Shared, so that a report copies no text.
    who: Arc<Who>,
    raw: RawPad,
    /// Its reports carry the focus they were read in, and count only in the same one.
    guarded: bool,
    /// Guarded, and not read since the focus changed: at rest until it is.
    outdated: bool,
    taps: Taps,
    presses: u32,
    admitted_by_press: bool,
    battery: Option<Battery>,
    motion: Option<Motion>,
}

#[derive(Default)]
struct State {
    next: u64,
    devices: Vec<Device>,
    seating: Seating,
    keyboard: Keyboard,
    keyboard_there: bool,
    keyboard_player: Option<usize>,
    unfocused: bool,
    /// Counts focus changes.
    focus: u64,
}
impl State {
    fn at(&mut self, id: DeviceId) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.id == id)
    }
    fn of(&self, player: usize) -> Option<&Device> {
        let id = self.seating.table()[player]?;
        self.devices.iter().find(|d| d.id == id)
    }
}

type Listener = Arc<dyn Fn(&Table) + Send + Sync>;
type Later = Box<dyn Fn(Duration) + Send + Sync>;

/// Rules:
/// * [`seating`](crate::seating) says who sits where. A controller that comes back gets its place back; another one takes
///   the lowest free place, as in Windows. Unplugging moves nobody else.
/// * A fifth controller waits. It gets a place that has come free when someone presses a button on it.
/// * The keyboard and mouse belong to one player, who may use a controller as well.
/// * While the app is in the background every controller is at rest, and held keys are let go. A report that was read
///   before the app came back never presses a button afterwards.
pub struct Hub {
    input: Arc<Input>,
    state: Mutex<State>,
    listener: Mutex<Option<Listener>>,
    later: Mutex<Option<Later>>,
    /// Whether `later` is there, for every report to ask without a lock.
    keeps: AtomicBool,
}

impl Hub {
    pub fn new(input: Arc<Input>) -> Self {
        Self {
            input,
            state: Mutex::default(),
            listener: Mutex::default(),
            later: Mutex::default(),
            keeps: AtomicBool::new(false),
        }
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Called after every change of the places, with who sits where, on the thread that caused it: for lights and
    /// motors. It may call the hub.
    pub fn set_seat_listener(&self, listener: Option<Listener>) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = listener;
    }
    /// With this, a short tap is shown for 21 ms however short it was. The function must have
    /// [`let_taps_go`](Self::let_taps_go) called after the time it is given, and must not call the hub itself.
    pub fn keep_taps(&self, later: Option<Later>) {
        self.keeps.store(later.is_some(), Relaxed);
        *self.later.lock().unwrap_or_else(PoisonError::into_inner) = later;
    }
    pub fn let_taps_go(&self) {
        self.let_taps_go_at(Instant::now());
    }
    fn let_taps_go_at(&self, now: Instant) {
        let mut s = self.state();
        let mut more = false;
        for d in &mut s.devices {
            if d.taps.kept != 0 {
                more |= d.taps.let_go(now);
            }
        }
        for player in 0..PLAYERS {
            self.show(&s, player);
        }
        drop(s);
        if more {
            self.call_later(TAP);
        }
    }
    fn call_later(&self, time: Duration) {
        if let Some(later) = &*self.later.lock().unwrap_or_else(PoisonError::into_inner) {
            later(time);
        }
    }

    /// Does `f`, then what a change of the places brings with it.
    fn change<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.state();
        let before = s.seating.table();
        let result = f(&mut s);
        let after = s.seating.table();
        for player in 0..PLAYERS {
            if before[player] != after[player] {
                // With a keyboard the player stays, but the motors are gone.
                let can = s.of(player).is_some_and(|d| d.info.can_rumble);
                self.show(&s, player);
                self.input.set_can_rumble(player, can);
            }
        }
        drop(s);
        if before != after {
            let listener = self
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(listener) = listener {
                listener(&after);
            }
        }
        result
    }

    pub fn connect(&self, name: &str, can_rumble: bool) -> (DeviceId, Option<usize>) {
        let info = DeviceInfo {
            name: name.to_owned(),
            kind: Kind::from_name(name),
            can_rumble,
            ..DeviceInfo::default()
        };
        let id = self.announce(info, false);
        (id, self.admit(id))
    }
    /// A controller whose reports come through [`report`](Self::report). It has no place before
    /// [`admit`](Self::admit), so that its reader can note its number first.
    pub fn connect_device(&self, info: DeviceInfo) -> DeviceId {
        self.announce(info, true)
    }
    fn announce(&self, info: DeviceInfo, guarded: bool) -> DeviceId {
        let mut s = self.state();
        s.next += 1;
        let id = DeviceId(s.next);
        s.devices.push(Device {
            id,
            who: Arc::new(Who {
                ids: info.ids.clone(),
                name: info.name.clone(),
            }),
            info,
            raw: RawPad::default(),
            guarded,
            outdated: false,
            taps: Taps::default(),
            presses: 0,
            admitted_by_press: false,
            battery: None,
            motion: None,
        });
        id
    }
    /// Gives a new controller its place, if there is one and it need not be pressed first.
    pub fn admit(&self, id: DeviceId) -> Option<usize> {
        self.change(|s| {
            let who = s
                .at(id)
                .filter(|d| d.info.join == Join::OnConnect)?
                .who
                .clone();
            s.seating.take(id, &who)
        })
    }
    /// A pair of Joy-Cons lost or got a half: the same player, under another name.
    pub fn rename(&self, id: DeviceId, info: DeviceInfo) {
        let mut s = self.state();
        let Some(d) = s.at(id) else { return };
        d.who = Arc::new(Who {
            ids: info.ids.clone(),
            name: info.name.clone(),
        });
        d.info = info;
        let who = d.who.clone();
        s.seating.rename(id, &who);
    }

    /// The player who lost it.
    pub fn disconnect(&self, id: DeviceId) -> Option<usize> {
        self.change(|s| {
            s.devices.retain(|d| d.id != id);
            s.seating.leave(id)
        })
    }

    pub fn player_of(&self, id: DeviceId) -> Option<usize> {
        self.state().seating.player_of(id)
    }
    pub fn seats(&self) -> Table {
        self.state().seating.table()
    }
    /// Every controller there is, in the order they connected.
    pub fn devices(&self) -> Vec<DeviceStatus> {
        let s = self.state();
        let status = |d: &Device| DeviceStatus {
            id: d.id,
            name: d.info.name.clone(),
            kind: d.info.kind,
            transport: d.info.transport,
            ids: d.info.ids.clone(),
            battery: d.battery,
            player: s.seating.player_of(d.id),
            can_rumble: d.info.can_rumble,
            presses: d.presses,
            admitted_by_press: d.admitted_by_press,
            held: pressed(&d.raw) != 0,
        };
        s.devices.iter().map(status).collect()
    }
    pub fn motion(&self, player: usize) -> Option<Motion> {
        let s = self.state();
        (player < PLAYERS && !s.unfocused).then(|| s.of(player)?.motion)?
    }

    /// Puts a controller in a player's place. Whoever sat there takes the place it had, or waits.
    pub fn claim(&self, id: DeviceId, player: usize) {
        self.change(|s| {
            if let Some(who) = s.at(id).map(|d| d.who.clone()) {
                s.seating.claim(id, &who, player);
            }
        });
    }
    pub fn swap_players(&self, a: usize, b: usize) {
        self.change(|s| s.seating.swap(a, b));
    }
    /// From now on the first controller to press a button is player 1, the next one player 2.
    pub fn begin_reorder(&self) {
        self.change(|s| {
            let held = s.devices.iter().filter(|d| pressed(&d.raw) != 0);
            let held = held.map(|d| d.id).collect();
            s.seating.begin_reorder(held);
        });
    }
    /// Controllers that pressed nothing go back to their old places, or to what is left.
    pub fn end_reorder(&self) {
        self.change(|s| {
            let waiting: Vec<_> = s
                .devices
                .iter()
                .filter(|d| s.seating.player_of(d.id).is_none())
                .map(|d| (d.id, Who::clone(&d.who)))
                .collect();
            s.seating.end_reorder(&waiting);
        });
    }
    pub fn is_reordering(&self) -> bool {
        self.state().seating.is_reordering()
    }

    /// Counts the times the app came to the front or left it. Ask before reading a controller, and hand it to
    /// [`report`](Self::report) with what was read.
    pub fn focus(&self) -> u64 {
        self.state().focus
    }
    pub fn report(&self, id: DeviceId, raw: RawPad, focus: u64) -> Taken {
        self.take(id, raw, Some(focus), Instant::now())
    }

    fn take(&self, id: DeviceId, raw: RawPad, focus: Option<u64>, now: Instant) -> Taken {
        let keeps = self.keeps.load(Relaxed);
        let (result, kept) = self.change(|s| {
            if focus.is_some_and(|f| f != s.focus) {
                return (Taken::Stale, false);
            }
            let unfocused = s.unfocused;
            let Some(d) = s.at(id) else {
                return (Taken::Unknown, false);
            };
            let before = if d.outdated { raw } else { d.raw };
            let fresh = pressed(&raw) & !pressed(&before) != 0;
            let kept = keeps && !unfocused && d.taps.moved(&before, &raw, now);
            d.raw = raw;
            d.outdated = false;
            d.presses += u32::from(fresh);
            match s.seating.player_of(id) {
                Some(player) => {
                    self.show(s, player);
                    (Taken::Yes, kept)
                }
                // In the background nobody joins.
                None if unfocused && focus.is_some() => (Taken::Yes, false),
                None => {
                    let who = s.at(id).map(|d| d.who.clone());
                    let seated = who.and_then(|w| s.seating.press(id, &w, pressed(&raw) != 0));
                    match seated {
                        Some(player) => {
                            if let Some(d) = s.at(id) {
                                d.admitted_by_press = fresh && d.info.join == Join::OnPress;
                            }
                            (Taken::Seated(player), kept)
                        }
                        None => (Taken::Yes, false),
                    }
                }
            }
        });
        if kept {
            self.call_later(TAP);
        }
        result
    }
    pub fn set_battery(&self, id: DeviceId, battery: Option<Battery>) {
        if let Some(d) = self.state().at(id) {
            d.battery = battery;
        }
    }
    pub fn set_motion(&self, id: DeviceId, motion: Motion) {
        if let Some(d) = self.state().at(id) {
            d.motion = Some(motion);
        }
    }

    /// Whose keyboard and mouse it is, 0 to 3. `None` when nobody plays with them.
    pub fn set_keyboard_player(&self, player: Option<usize>) {
        let mut s = self.state();
        let old = s.keyboard_player;
        s.keyboard_player = player.filter(|&p| p < PLAYERS);
        for p in [old, s.keyboard_player].into_iter().flatten() {
            self.show(&s, p);
        }
    }
    pub fn keyboard_there(&self, there: bool) {
        self.state().keyboard_there = there;
        self.keyboard(Keyboard::release);
    }
    pub fn key(&self, key: Key, down: bool) {
        self.keyboard(|k| k.key(key, down));
    }
    /// Mouse travel; right and up are positive. True when [`mouse_step`](Self::mouse_step) has to be called next, about
    /// every 8 ms until it says that the mouse is at rest.
    #[must_use]
    pub fn mouse_moved(&self, x: f32, y: f32) -> bool {
        let mut s = self.state();
        !s.unfocused && s.keyboard.moved(x, y)
    }
    /// `time` is how long the mouse travel since the last step took. False when the steps can stop.
    #[must_use]
    pub fn mouse_step(&self, time: Duration) -> bool {
        self.keyboard(|k| k.step(time))
    }
    fn keyboard<R>(&self, change: impl FnOnce(&mut Keyboard) -> R) -> R {
        let mut s = self.state();
        let result = change(&mut s.keyboard);
        if s.unfocused {
            s.keyboard.release();
        }
        if let Some(player) = s.keyboard_player {
            self.show(&s, player);
        }
        result
    }

    /// The app came to the front or left it.
    pub fn set_focused(&self, focused: bool) {
        let mut s = self.state();
        s.unfocused = !focused;
        s.focus += 1;
        s.keyboard.release();
        for d in &mut s.devices {
            d.taps = Taps::default();
            d.outdated = d.guarded;
            d.admitted_by_press = false;
            d.motion = None;
        }
        self.input.mute(!focused);
        for player in 0..PLAYERS {
            self.show(&s, player);
        }
    }

    fn show(&self, s: &State, player: usize) {
        let pad = s.of(player).map(|d| {
            let raw = if d.outdated {
                RawPad::default()
            } else {
                d.taps.show(d.raw)
            };
            (raw, d.info.rest)
        });
        let keys =
            (s.keyboard_there && s.keyboard_player == Some(player)).then(|| s.keyboard.raw());
        let rest = pad.map_or([0.; 2], |(_, rest)| rest);
        let raw = match (pad, keys) {
            (Some((a, _)), Some(b)) => Some(a.merge(b)),
            (a, b) => a.map(|(raw, _)| raw).or(b),
        };
        let state = raw.map(|raw| {
            if s.unfocused {
                PadState::default()
            } else {
                raw.to_state(&Tuning::resting(rest))
            }
        });
        self.input.publish(player, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Motors, button};

    impl Hub {
        /// A controller's new state, from no particular moment. The player, if that got it a place.
        fn pad_moved(&self, id: DeviceId, raw: RawPad) -> Option<usize> {
            match self.take(id, raw, None, Instant::now()) {
                Taken::Seated(player) => Some(player),
                _ => None,
            }
        }
    }
    use hn_abi::InputHost;

    fn hub() -> (Arc<Input>, Hub) {
        let input = Arc::new(Input::new());
        (input.clone(), Hub::new(input))
    }
    fn pressed(bits: u16) -> RawPad {
        RawPad {
            buttons: bits,
            ..RawPad::default()
        }
    }
    fn there(input: &Input) -> [bool; 4] {
        std::array::from_fn(|p| input.pad(p).is_some())
    }

    #[test]
    fn one_to_four_players_in_the_order_they_connect() {
        let (input, hub) = hub();
        let mut ids = vec![];
        for n in 0..4 {
            assert_eq!(there(&input), std::array::from_fn(|p| p < n));
            let (id, player) = hub.connect("Xbox", true);
            assert_eq!(player, Some(n));
            ids.push(id);
        }
        for (n, &id) in ids.iter().enumerate() {
            hub.pad_moved(id, pressed(1 << n));
        }
        for n in 0..4 {
            assert_eq!(input.pad(n).unwrap().buttons, 1 << n);
        }
    }

    #[test]
    fn unplugging_moves_nobody_and_the_same_kind_comes_back_to_its_place() {
        let (input, hub) = hub();
        let (a, _) = hub.connect("DualSense", true);
        let (b, _) = hub.connect("Xbox", true);
        let (c, _) = hub.connect("Switch Pro", true);
        hub.pad_moved(c, pressed(button::Y));
        hub.pad_moved(b, pressed(button::X));
        assert_eq!(hub.disconnect(b), Some(1));
        assert_eq!(hub.disconnect(a), Some(0));
        assert_eq!(hub.disconnect(a), None);
        assert_eq!(there(&input), [false, false, true, false]);
        assert_eq!(input.pad(2).unwrap().buttons, button::Y);
        // The lowest free place is 0, but the Xbox controller was player 2's.
        let (b2, player) = hub.connect("Xbox", true);
        assert_eq!(player, Some(1));
        // It comes back with nothing held, and late news of the old connection is ignored.
        hub.pad_moved(b, pressed(button::A));
        assert_eq!(input.pad(1), Some(PadState::default()));
        // Another kind replaces the lost one of player 1.
        assert_eq!(hub.connect("8BitDo", false).1, Some(0));
        assert_eq!(hub.player_of(b2), Some(1));
    }

    #[test]
    fn a_fifth_controller_waits_for_a_free_place_and_a_button() {
        let (input, hub) = hub();
        let ids: Vec<_> = (0..4).map(|_| hub.connect("Xbox", true).0).collect();
        let (fifth, player) = hub.connect("Xbox", true);
        assert_eq!(player, None);
        assert_eq!(hub.pad_moved(fifth, pressed(button::A)), None);
        hub.disconnect(ids[2]);
        let resting = RawPad {
            left: [0.1, 0.],
            ..RawPad::default()
        };
        assert_eq!(hub.pad_moved(fifth, resting), None);
        assert_eq!(input.pad(2), None);
        assert_eq!(hub.pad_moved(fifth, pressed(button::A)), Some(2));
        assert_eq!(input.pad(2).unwrap().buttons, button::A);
        assert!(input.can_rumble(2));
    }

    #[test]
    fn rumble_follows_the_seat() {
        let (input, hub) = hub();
        let (a, _) = hub.connect("Xbox", true);
        hub.connect("Old joystick", false);
        input.rumble(0, 100, 200);
        input.rumble(1, 100, 200);
        assert_eq!(
            input.running_motors(0),
            Motors {
                low: 100,
                high: 200
            }
        );
        assert_eq!(input.running_motors(1), Motors::default());
        // Input goes on while the motors run.
        hub.pad_moved(a, pressed(button::B));
        assert_eq!(input.running_motors(0).low, 100);
        hub.disconnect(a);
        assert_eq!(input.running_motors(0), Motors::default());
    }

    #[test]
    fn a_keyboard_is_a_player_and_shares_with_a_controller() {
        let (input, hub) = hub();
        hub.set_keyboard_player(Some(1));
        assert_eq!(there(&input), [false; 4]);
        hub.keyboard_there(true);
        assert_eq!(there(&input), [false, true, false, false]);
        assert_eq!(hub.connect("Xbox", true).1, Some(0));
        let (pad, player) = hub.connect("Xbox", true);
        assert_eq!(player, Some(1));
        hub.key(Key::Key(0x2c), true);
        hub.pad_moved(pad, pressed(button::X));
        assert_eq!(input.pad(1).unwrap().buttons, button::A | button::X);
        // Unplugging the controller leaves the keyboard, without motors.
        input.rumble(1, 9, 9);
        hub.disconnect(pad);
        assert_eq!(input.pad(1).unwrap().buttons, button::A);
        assert_eq!(input.running_motors(1), Motors::default());
        hub.keyboard_there(false);
        assert_eq!(input.pad(1), None);
    }

    #[test]
    fn the_mouse_looks_and_comes_to_rest() {
        let (input, hub) = hub();
        hub.keyboard_there(true);
        hub.set_keyboard_player(Some(0));
        assert!(hub.mouse_moved(0., 1000.));
        assert!(hub.mouse_step(Duration::from_millis(8)));
        assert_eq!(input.pad(0).unwrap().right_y, 32767);
        assert!(!hub.mouse_step(Duration::from_millis(8)));
        assert_eq!(input.pad(0), Some(PadState::default()));
    }

    #[test]
    fn leaving_the_app_lets_everything_go() {
        let (input, hub) = hub();
        let (id, _) = hub.connect("Xbox", true);
        hub.keyboard_there(true);
        hub.set_keyboard_player(Some(0));
        hub.key(Key::MouseLeft, true);
        hub.pad_moved(id, pressed(button::A));
        input.rumble(0, 1, 1);
        hub.set_focused(false);
        assert_eq!(input.pad(0), Some(PadState::default()));
        assert_eq!(input.running_motors(0), Motors::default());
        hub.key(Key::MouseLeft, true);
        assert!(!hub.mouse_moved(5., 5.));
        hub.set_focused(true);
        // The controller button is still down; the key was let go and has to be pressed again.
        let pad = input.pad(0).unwrap();
        assert_eq!((pad.buttons, pad.right_trigger), (button::A, 0));
        assert_eq!(input.running_motors(0), Motors { low: 1, high: 1 });
        assert!(hub.mouse_moved(5., 5.));
    }

    fn device(name: &str, join: Join) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            can_rumble: true,
            join,
            ..DeviceInfo::default()
        }
    }

    #[test]
    fn a_report_from_before_a_focus_change_never_sticks() {
        let (input, hub) = hub();
        let id = hub.connect_device(device("Xbox", Join::OnConnect));
        assert_eq!(hub.admit(id), Some(0));
        let before = hub.focus();
        assert_eq!(hub.report(id, pressed(button::A), before), Taken::Yes);
        assert_eq!(input.pad(0).unwrap().buttons, button::A);
        hub.set_focused(false);
        // Read before, delivered after: refused in the background, and refused again when the app is back.
        assert_eq!(hub.report(id, pressed(button::B), before), Taken::Stale);
        hub.set_focused(true);
        assert_eq!(hub.report(id, pressed(button::B), before), Taken::Stale);
        // What was held before is not taken for granted either, until the controller is read again.
        assert_eq!(input.pad(0), Some(PadState::default()));
        let now = hub.focus();
        assert_eq!(hub.report(id, pressed(button::X), now), Taken::Yes);
        assert_eq!(input.pad(0).unwrap().buttons, button::X);
        // Held across the change is not a new press.
        assert_eq!(hub.devices()[0].presses, 1);
        assert_eq!(hub.report(DeviceId(99), pressed(1), now), Taken::Unknown);
    }

    #[test]
    fn a_device_that_may_be_no_controller_joins_with_a_press() {
        let (input, hub) = hub();
        let id = hub.connect_device(device("Receiver", Join::OnPress));
        assert_eq!(hub.admit(id), None);
        assert!(!hub.devices()[0].admitted_by_press);
        assert_eq!(hub.report(id, RawPad::default(), hub.focus()), Taken::Yes);
        assert_eq!(there(&input), [false; 4]);
        hub.set_focused(false);
        assert_eq!(hub.report(id, pressed(1), hub.focus()), Taken::Yes);
        hub.set_focused(true);
        let trigger = RawPad {
            right_trigger: 1.,
            ..RawPad::default()
        };
        assert_eq!(hub.report(id, trigger, hub.focus()), Taken::Seated(0));
        assert_eq!(input.pad(0).unwrap().right_trigger, 255);
        assert!(input.can_rumble(0));
    }

    #[test]
    fn only_a_fresh_press_that_admitted_a_pad_can_join_at_first_sight() {
        let (_input, hub) = hub();
        let id = hub.connect_device(device("Receiver", Join::OnPress));
        assert_eq!(
            hub.report(id, pressed(button::A), hub.focus()),
            Taken::Seated(0)
        );
        assert!(hub.devices()[0].admitted_by_press);
        hub.set_focused(false);
        assert!(!hub.devices()[0].admitted_by_press);
    }

    #[test]
    fn a_tap_shorter_than_a_game_step_is_seen() {
        let (input, hub) = hub();
        let asked = Arc::new(Mutex::new(0));
        let count = asked.clone();
        hub.keep_taps(Some(Box::new(move |_| *count.lock().unwrap() += 1)));
        let (id, _) = hub.connect("Xbox", true);
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let tap = RawPad {
            right_trigger: 0.9,
            ..pressed(button::X)
        };
        hub.take(id, tap, None, start);
        hub.take(id, RawPad::default(), None, ms(2));
        let pad = input.pad(0).unwrap();
        assert_eq!((pad.buttons, pad.right_trigger), (button::X, 230));
        assert_eq!(*asked.lock().unwrap(), 1);
        hub.let_taps_go_at(ms(10));
        assert_eq!(input.pad(0).unwrap().buttons, button::X);
        assert_eq!(*asked.lock().unwrap(), 2);
        hub.let_taps_go_at(ms(21));
        assert_eq!(input.pad(0), Some(PadState::default()));
        // A press held longer ends when it ends, and leaving the app ends everything.
        hub.take(id, tap, None, ms(100));
        hub.take(id, RawPad::default(), None, ms(140));
        assert_eq!(input.pad(0), Some(PadState::default()));
        hub.take(id, tap, None, ms(200));
        hub.take(id, RawPad::default(), None, ms(201));
        hub.set_focused(false);
        hub.set_focused(true);
        assert_eq!(input.pad(0), Some(PadState::default()));
    }

    #[test]
    fn places_change_with_lights_and_motors() {
        let (input, hub) = hub();
        let heard: Arc<Mutex<Vec<Table>>> = Arc::default();
        let log = heard.clone();
        hub.set_seat_listener(Some(Arc::new(move |t| log.lock().unwrap().push(*t))));
        let (a, _) = hub.connect("Xbox", true);
        let (b, _) = hub.connect("DualSense", false);
        hub.pad_moved(b, pressed(button::Y));
        hub.claim(b, 0);
        assert_eq!(hub.seats(), [Some(b), Some(a), None, None]);
        assert_eq!(input.pad(0).unwrap().buttons, button::Y);
        assert!(!input.can_rumble(0) && input.can_rumble(1));
        hub.swap_players(0, 1);
        assert_eq!(
            *heard.lock().unwrap(),
            [
                [Some(a), None, None, None],
                [Some(a), Some(b), None, None],
                [Some(b), Some(a), None, None],
                [Some(a), Some(b), None, None],
            ]
        );
        // B still holds Y, so it has to let go before it can be player 1.
        hub.begin_reorder();
        assert_eq!(there(&input), [false; 4]);
        assert_eq!(hub.pad_moved(b, pressed(button::Y)), None);
        hub.pad_moved(b, RawPad::default());
        assert_eq!(hub.pad_moved(b, pressed(button::Y)), Some(0));
        hub.end_reorder();
        assert_eq!(hub.seats(), [Some(b), Some(a), None, None]);
        assert!(!hub.is_reordering());
    }

    #[test]
    fn a_lobby_sees_kinds_batteries_and_what_they_are_known_by() {
        let (_, hub) = hub();
        let (a, _) = hub.connect("Pro Controller", true);
        assert_eq!(hub.devices()[0].kind, Kind::SwitchPro);
        assert!(hub.devices()[0].ids.is_empty());
        hub.pad_moved(a, pressed(button::GUIDE));
        hub.set_battery(
            a,
            Some(Battery {
                level: 0.5,
                charging: true,
            }),
        );
        hub.rename(
            a,
            DeviceInfo {
                kind: Kind::JoyConLeft,
                ids: vec!["aa:bb".into()],
                ..device("Joy-Con (L)", Join::OnConnect)
            },
        );
        let status = hub.devices().remove(0);
        assert_eq!(
            (status.player, status.held, status.kind),
            (Some(0), true, Kind::JoyConLeft)
        );
        assert_eq!(status.battery.unwrap().level, 0.5);
        assert_eq!(status.ids, ["aa:bb"]);
    }

    #[test]
    fn a_controllers_own_rest_is_no_push() {
        let (input, hub) = hub();
        let info = DeviceInfo {
            rest: [0.12, 0.12],
            ..device("8BitDo", Join::OnConnect)
        };
        let id = hub.connect_device(info);
        hub.admit(id);
        let push = |x| RawPad {
            left: [x, 0.],
            ..RawPad::default()
        };
        let read = |x| {
            hub.report(id, push(x), hub.focus());
            input.pad(0).unwrap().left_x
        };
        assert_eq!((read(0.11), read(1.)), (0, 32767));
        assert_eq!(read(0.56), 16384);
    }
}
