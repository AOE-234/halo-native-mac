//! Apple's GameController framework: what is plugged in, and what it reports.
//!
//! Reports arrive on a queue of our own, not on the main thread, so a busy window does not delay a button, and every one
//! of them is kept in order, so a short tap is not lost behind a newer report. Connections are announced on the main
//! thread, which has to run its run loop, as any Mac app's does.
//!
//! What the framework does not read, or not well, is read by [`mac`](crate::mac) on a thread of its own. Which of the two
//! reads a controller is decided there ([`arbiter`](crate::arbiter)); here its word is carried out.
use crate::{
    Battery, DeviceId, DeviceInfo, Hub, Input, Join, Key, Kind, MotorSink, Motors, PLAYER_COLORS,
    PLAYERS, RawPad, Taken, Transport,
    arbiter::Listed,
    button,
    finding::{Discovery, Heard, Pair},
    haptics::{Carry, Haptics},
    mac::{self, Classic, Msg, Runner, Told, Which},
    pairing::{Bluetooth, Effect},
    proto::erm::Route,
    seating::Table,
};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::{
    AnyThread, Message, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSString, ns_string};
use objc2_game_controller::*;
use std::{
    cell::{Cell, RefCell},
    ptr::{NonNull, null_mut},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

/// Time between two looks at the mouse. The game looks 60 times a second.
const MOUSE_STEP: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Whose keyboard and mouse it is. With `None` they are not looked at, now or later.
    pub keyboard_player: Option<usize>,
    /// Keep listening while another app is in front. For tools, not for play.
    pub background: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            keyboard_player: Some(0),
            background: false,
        }
    }
}

/// Which controllers are read beside those of Apple's framework.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Readers {
    /// DualShock 3, Joy-Cons, a second Pro Controller, Steam Controllers, and what the framework does not know.
    pub hid: bool,
    /// Wired Xbox One and Xbox 360 controllers that macOS leaves alone.
    pub usb: bool,
    /// Switch 2 controllers without a cable. Works only in an app whose `Info.plist` has
    /// `NSBluetoothAlwaysUsageDescription`; without it Bluetooth is not touched.
    pub bluetooth: bool,
}
impl Default for Readers {
    fn default() -> Self {
        Self {
            hid: true,
            usb: true,
            bluetooth: true,
        }
    }
}
impl Readers {
    pub const NONE: Self = Self {
        hid: false,
        usb: false,
        bluetooth: false,
    };
}

/// Reports that are kept while the queue is busy: Apple's number for missing none.
const KEPT_REPORTS: isize = 20;
const BATTERY_STEP: Duration = Duration::from_secs(20);

/// A controller of Apple's framework.
struct Pad {
    controller: Carry<GCController>,
    /// Its number for the arbiter.
    key: u64,
    category: String,
    name: String,
    haptics: bool,
    /// With its reports in order. `None` for one whose values an app sets.
    live: Option<Carry<GCControllerLiveInput>>,
    /// Its number in the hub, while it is read here.
    hub: Mutex<Option<DeviceId>>,
    /// The hub's [`focus`](Hub::focus) when it was last read as it is.
    seen: AtomicU64,
    /// Something was pressed or pushed on it.
    moved: AtomicBool,
}
// SAFETY: the framework's objects may be used from any thread, and are only read here.
unsafe impl Sync for Pad {}
impl Pad {
    fn id(&self) -> Option<DeviceId> {
        *lock(&self.hub)
    }
}

struct Shared {
    hub: Arc<Hub>,
    haptics: Haptics,
    queue: DispatchRetained<DispatchQueue>,
    pads: Mutex<Vec<Arc<Pad>>>,
    /// What was last said about them.
    told: Mutex<Told>,
    /// One at a time: who comes, who goes and who is read here.
    turn: Mutex<()>,
    lit: Mutex<Lit>,
    /// Our app is the one in front.
    front: AtomicBool,
    /// Listens while it is not.
    background: AtomicBool,
    /// Somebody's controller is not there.
    awaited: AtomicBool,
    runner: OnceLock<Box<dyn Fn(Msg) + Send + Sync>>,
}
#[derive(Default)]
struct Lit {
    /// Whose lights and motors are set: which player has which of the framework's controllers.
    seats: [Option<u64>; PLAYERS],
    shaken: [bool; PLAYERS],
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rumble goes both ways; whoever has the player's controller plays it.
struct Sink(Weak<Shared>);
impl MotorSink for Sink {
    fn set(&self, player: usize, motors: Motors) {
        if let Some(shared) = self.0.upgrade() {
            shared.haptics.set(player, motors);
            shared.post(Msg::Motors(player, motors));
        }
    }
}

/// Live input for an [`Input`], from now until it is dropped. Make it and drop it on the main thread.
pub struct Native {
    runner: Option<Runner>,
    shared: Arc<Shared>,
    watching: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    keyboard: bool,
    classic: RefCell<Classic>,
    /// The guide is open.
    listening: Cell<bool>,
    wireless: Cell<bool>,
    bluetooth_reader: bool,
    /// The last one to be paired is a Switch 2 controller.
    pairs_switch_2: Cell<bool>,
}

/// The framework names a Nintendo controller's buttons by their letters, and every other one's by their place, as on an
/// Xbox controller.
fn has_nintendo_letters(category: &str) -> bool {
    category == "Switch Pro Controller"
        || category.contains("Joy-Con")
        || category.contains("Switch 2")
}
/// Nintendo's A is on the right and its B at the bottom, its X on top and its Y on the left.
fn by_place(buttons: u16, nintendo_letters: bool) -> u16 {
    if !nintendo_letters {
        return buttons;
    }
    let pairs = [(button::A, button::B), (button::X, button::Y)];
    pairs.into_iter().fold(buttons, |all, (one, other)| {
        let kept = all & !(one | other);
        kept | if all & one != 0 { other } else { 0 } | if all & other != 0 { one } else { 0 }
    })
}

/// What a controller holds now. Buttons count by their place: A is the lowest of the four on every controller.
pub fn read_gamepad(pad: &GCExtendedGamepad) -> RawPad {
    // SAFETY: plain getters.
    unsafe {
        let dpad = pad.dpad();
        let mut buttons = 0;
        for (bit, down) in [
            (button::A, Some(pad.buttonA())),
            (button::B, Some(pad.buttonB())),
            (button::X, Some(pad.buttonX())),
            (button::Y, Some(pad.buttonY())),
            (button::LEFT_SHOULDER, Some(pad.leftShoulder())),
            (button::RIGHT_SHOULDER, Some(pad.rightShoulder())),
            (button::LEFT_THUMB, pad.leftThumbstickButton()),
            (button::RIGHT_THUMB, pad.rightThumbstickButton()),
            (button::START, Some(pad.buttonMenu())),
            (button::BACK, pad.buttonOptions()),
            (button::GUIDE, pad.buttonHome()),
            (button::UP, Some(dpad.up())),
            (button::DOWN, Some(dpad.down())),
            (button::LEFT, Some(dpad.left())),
            (button::RIGHT, Some(dpad.right())),
        ] {
            if down.is_some_and(|b| b.isPressed()) {
                buttons |= bit;
            }
        }
        let letters = pad
            .controller()
            .is_some_and(|c| has_nintendo_letters(&c.productCategory().to_string()));
        let stick = |s: Retained<GCControllerDirectionPad>| [s.xAxis().value(), s.yAxis().value()];
        RawPad {
            buttons: by_place(buttons, letters),
            left: stick(pad.leftThumbstick()),
            right: stick(pad.rightThumbstick()),
            left_trigger: pad.leftTrigger().value(),
            right_trigger: pad.rightTrigger().value(),
        }
    }
}

/// The same of one of the states that the framework keeps in order.
fn read_state(state: &GCControllerInputState, nintendo_letters: bool) -> RawPad {
    // SAFETY: plain getters. The names are the framework's constants. A pressed input is a `GCPressedStateInput` and a
    // `GCLinearInput`, which have these two getters.
    unsafe {
        let (all_buttons, all_pads) = (state.buttons(), state.dpads());
        let input = |name: Option<&'static NSString>| {
            all_buttons.elementForAlias(name?).map(|b| b.pressedInput())
        };
        let is_down = |input: &AnyObject| -> bool { msg_send![input, isPressed] };
        let mut buttons = 0;
        for (bit, name) in [
            (button::A, GCInputButtonA),
            (button::B, GCInputButtonB),
            (button::X, GCInputButtonX),
            (button::Y, GCInputButtonY),
            (button::LEFT_SHOULDER, GCInputLeftShoulder),
            (button::RIGHT_SHOULDER, GCInputRightShoulder),
            (button::LEFT_THUMB, GCInputLeftThumbstickButton),
            (button::RIGHT_THUMB, GCInputRightThumbstickButton),
            (button::START, GCInputButtonMenu),
            (button::BACK, GCInputButtonOptions),
            (button::GUIDE, GCInputButtonHome),
        ] {
            if input(name).is_some_and(|b| is_down(&b)) {
                buttons |= bit;
            }
        }
        let pad = |name: Option<&'static NSString>| all_pads.elementForAlias(name?);
        if let Some(dpad) = pad(GCInputDirectionPad) {
            for (bit, way) in [
                (button::UP, dpad.up()),
                (button::DOWN, dpad.down()),
                (button::LEFT, dpad.left()),
                (button::RIGHT, dpad.right()),
            ] {
                if is_down(&way) {
                    buttons |= bit;
                }
            }
        }
        let stick = |name| pad(name).map_or([0.; 2], |s| [s.xAxis().value(), s.yAxis().value()]);
        let pull = |name| input(name).map_or(0., |t| -> f32 { msg_send![&t, value] });
        RawPad {
            buttons: by_place(buttons, nintendo_letters),
            left: stick(GCInputLeftThumbstick),
            right: stick(GCInputRightThumbstick),
            left_trigger: pull(GCInputLeftTrigger),
            right_trigger: pull(GCInputRightTrigger),
        }
    }
}

fn read_battery(controller: &GCController) -> Option<Battery> {
    // SAFETY: plain getters.
    let (level, state) = unsafe {
        let battery = controller.battery()?;
        (battery.batteryLevel(), battery.batteryState())
    };
    battery(level, state)
}
/// Controllers on a cable, and some others, have a battery object that knows nothing.
fn battery(level: f32, state: GCDeviceBatteryState) -> Option<Battery> {
    (state != GCDeviceBatteryState::Unknown && (0. ..=1.).contains(&level)).then_some(Battery {
        level,
        charging: state != GCDeviceBatteryState::Discharging,
    })
}

/// What tells this controller from another of its kind, also in the next program. Apple keeps such a number, but
/// publishes no name for it, so it is asked for only where it is there, and nothing depends on getting one.
fn ids(controller: &GCController) -> Vec<String> {
    let name = sel!(persistentIdentifier);
    if !controller.respondsToSelector(name) {
        return vec![];
    }
    // SAFETY: it answers to that name, which takes nothing and gives an object or nil, as its own signature says.
    let id: Option<Retained<AnyObject>> = unsafe { msg_send![controller, persistentIdentifier] };
    id.and_then(|id| id.downcast::<NSString>().ok())
        .map(|id| id.to_string())
        .filter(|id| !id.is_empty())
        .into_iter()
        .collect()
}

impl Shared {
    fn pads(&self) -> MutexGuard<'_, Vec<Arc<Pad>>> {
        lock(&self.pads)
    }
    /// A copy, so that nothing is locked while something is done with them.
    fn all_pads(&self) -> Vec<Arc<Pad>> {
        self.pads().clone()
    }
    fn post(&self, msg: Msg) {
        if let Some(post) = self.runner.get() {
            post(msg);
        }
    }

    fn connect(self: &Arc<Self>, controller: &GCController) {
        static KEYS: AtomicU64 = AtomicU64::new(1);
        // SAFETY: documented calls on a live controller. The handler blocks hold the controller weakly, so there is no
        // circle of owners.
        unsafe {
            // Remotes and single halves have no sticks and triggers to play with.
            let Some(gamepad) = controller.extendedGamepad() else {
                return;
            };
            if self
                .pads()
                .iter()
                .any(|p| std::ptr::eq(p.controller.get(), controller))
            {
                return;
            }
            // Otherwise macOS keeps these for a moment to see whether they are meant for itself.
            let home = gamepad.buttonHome();
            for button in [Some(gamepad.buttonMenu()), gamepad.buttonOptions(), home]
                .into_iter()
                .flatten()
            {
                button.setPreferredSystemGestureState(GCSystemGestureState::Disabled);
            }
            let category = controller.productCategory().to_string();
            let name = controller
                .vendorName()
                .map_or_else(|| category.clone(), |n| n.to_string());
            let pad = Arc::new(Pad {
                controller: Carry(controller.retain()),
                key: KEYS.fetch_add(1, SeqCst),
                haptics: controller.haptics().is_some(),
                live: (!controller.isSnapshot()).then(|| Carry(controller.input())),
                category,
                name,
                hub: Mutex::default(),
                seen: AtomicU64::new(u64::MAX),
                moved: AtomicBool::new(false),
            });
            self.pads().push(pad.clone());
            let (shared, weak) = (Arc::downgrade(self), Arc::downgrade(&pad));
            let read = move || {
                if let (Some(shared), Some(pad)) = (shared.upgrade(), weak.upgrade()) {
                    autoreleasepool(|_| shared.read(&pad, false));
                }
            };
            if let Some(live) = &pad.live {
                let live = live.get();
                // In this order, as Apple's header asks.
                live.setQueue(Some(&self.queue));
                live.setInputStateQueueDepth(KEPT_REPORTS);
                let come = RcBlock::new(
                    move |_: NonNull<ProtocolObject<dyn GCDevicePhysicalInput>>| read(),
                );
                live.setInputStateAvailableHandler(Some(&come));
            } else {
                controller.setHandlerQueue(&self.queue);
                let changed = RcBlock::new(
                    move |_: NonNull<GCExtendedGamepad>, _: NonNull<GCControllerElement>| read(),
                );
                gamepad.setValueChangedHandler(RcBlock::as_ptr(&changed));
            }
        }
        self.sort_out();
    }

    /// Reads here what is to be read here, and nothing else.
    fn sort_out(self: &Arc<Self>) {
        let _turn = lock(&self.turn);
        for pad in self.all_pads() {
            let unread = lock(&self.told).unread.contains(&pad.key);
            match (unread, pad.id()) {
                (true, Some(id)) => {
                    *lock(&pad.hub) = None;
                    self.hub.disconnect(id);
                }
                (false, None) => {
                    let id = self.hub.connect_device(DeviceInfo {
                        kind: Kind::from_category(&pad.category, &pad.name),
                        name: pad.name.clone(),
                        transport: Transport::Unknown,
                        ids: ids(pad.controller.get()),
                        can_rumble: pad.haptics || Route::any(&pad.category, &pad.name, false),
                        // The framework has dealt with that already.
                        rest: [0.; 2],
                        join: Join::OnConnect,
                    });
                    *lock(&pad.hub) = Some(id);
                    self.hub.set_battery(id, read_battery(pad.controller.get()));
                    self.hub.admit(id);
                    // What was already held when it came.
                    self.read_later(&pad);
                }
                _ => {}
            }
        }
        self.tell_listed();
        self.seats();
    }
    fn tell_listed(&self) {
        let listed = |p: &Arc<Pad>| {
            let (category, name) = (p.category.clone(), p.name.clone());
            let listed = Listed {
                id: p.key,
                category,
                name,
                moved: p.moved.load(SeqCst),
                haptics: p.haptics,
            };
            (listed, p.id())
        };
        let all = self.pads().iter().map(listed).collect();
        self.post(Msg::Listed(all));
    }
    fn told(self: &Arc<Self>, told: Told) {
        *lock(&self.told) = told;
        self.sort_out();
    }

    /// On the reports' own queue, so that it cannot overtake a report.
    fn read_later(self: &Arc<Self>, pad: &Arc<Pad>) {
        let (shared, pad) = (Arc::downgrade(self), pad.clone());
        self.queue.exec_async(move || {
            if let Some(shared) = shared.upgrade() {
                autoreleasepool(|_| shared.read(&pad, true));
            }
        });
    }
    /// On the queue: everything that waits, in order. `again`: read it as it is as well.
    fn read(&self, pad: &Pad, again: bool) {
        if again {
            pad.seen.store(u64::MAX, SeqCst);
        }
        let Some(live) = &pad.live else {
            loop {
                let focus = self.hub.focus();
                // SAFETY: a plain getter.
                let Some(gamepad) = (unsafe { pad.controller.get().extendedGamepad() }) else {
                    return;
                };
                if !self.take(pad, read_gamepad(&gamepad), focus) {
                    return;
                }
            }
        };
        let (live, letters) = (live.get(), has_nintendo_letters(&pad.category));
        loop {
            let focus = self.hub.focus();
            if pad.seen.swap(focus, SeqCst) != focus {
                // What waits is from before the app came to the front, or left it. The controller as it is now, instead.
                // SAFETY: plain getters, on the only queue that takes from this controller.
                let now = unsafe {
                    (0..4 * KEPT_REPORTS)
                        .take_while(|_| live.nextInputState().is_some())
                        .count();
                    live.capture()
                };
                if self.take(pad, read_state(&now, letters), focus) {
                    pad.seen.store(u64::MAX, SeqCst);
                    continue;
                }
            }
            // SAFETY: as above.
            while let Some(state) = unsafe { live.nextInputState() } {
                if self.take(pad, read_state(&state, letters), focus) {
                    pad.seen.store(u64::MAX, SeqCst);
                    break;
                }
            }
            if pad.seen.load(SeqCst) == focus {
                return;
            }
        }
    }
    /// True when it came too late and has to be read again.
    fn take(&self, pad: &Pad, raw: RawPad, focus: u64) -> bool {
        let pushed = [raw.left, raw.right]
            .iter()
            .flatten()
            .any(|v| v.abs() > 0.5);
        if (raw.buttons != 0 || pushed) && !pad.moved.swap(true, SeqCst) {
            // The arbiter asks whether anything ever came from it.
            self.tell_listed();
        }
        pad.id()
            .is_some_and(|id| self.hub.report(id, raw, focus) == Taken::Stale)
    }

    /// Lights and motors, for whoever sits where now.
    fn seats(&self) {
        let mut lit = lock(&self.lit);
        let table: Table = self.hub.seats();
        self.post(Msg::Seats(table));
        let pads = self.all_pads();
        let shaken = lock(&self.told).shaken.clone();
        let of = |id: Option<DeviceId>| pads.iter().find(|p| id.is_some() && p.id() == id);
        let seats = table.map(|id| of(id).map(|p| p.key));
        for pad in &pads {
            let before = lit.seats.iter().position(|k| *k == Some(pad.key));
            let player = seats.iter().position(|k| *k == Some(pad.key));
            if before != player {
                light(pad.controller.get(), player);
            }
        }
        for player in 0..PLAYERS {
            let shaken = table[player].is_some_and(|id| shaken.contains(&id));
            if (lit.seats[player], lit.shaken[player]) != (seats[player], shaken) {
                lit.shaken[player] = shaken;
                let pad = of(table[player]).filter(|_| !shaken);
                self.haptics
                    .seat(player, pad.map(|p| Carry(p.controller.get().retain())));
            }
        }
        lit.seats = seats;
    }

    fn disconnect(self: &Arc<Self>, controller: &GCController) {
        {
            let _turn = lock(&self.turn);
            let mut pads = self.pads();
            let Some(at) = pads
                .iter()
                .position(|p| std::ptr::eq(p.controller.get(), controller))
            else {
                return;
            };
            let pad = pads.remove(at);
            drop(pads);
            forget(&pad);
            let id = lock(&pad.hub).take();
            if let Some(id) = id {
                self.hub.disconnect(id);
            }
        }
        self.sort_out();
    }

    fn look_at_batteries_later(self: &Arc<Self>) {
        let shared = Arc::downgrade(self);
        let when = DispatchTime::NOW.time(BATTERY_STEP.as_nanos() as i64);
        // Fails only for a time that cannot be expressed.
        let _ = self.queue.after(when, move || {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            autoreleasepool(|_| {
                for pad in shared.all_pads() {
                    if let Some(id) = pad.id() {
                        shared
                            .hub
                            .set_battery(id, read_battery(pad.controller.get()));
                    }
                }
            });
            shared.look_at_batteries_later();
        });
    }

    fn watch_keyboard(self: &Arc<Self>) {
        // SAFETY: documented calls on the framework's own keyboard object.
        unsafe {
            let keyboard = GCKeyboard::coalescedKeyboard();
            self.hub.keyboard_there(keyboard.is_some());
            let Some(keyboard) = keyboard else { return };
            keyboard.setHandlerQueue(&self.queue);
            let Some(keys) = keyboard.keyboardInput() else {
                return;
            };
            let shared = Arc::downgrade(self);
            let changed = RcBlock::new(
                move |_: NonNull<GCKeyboardInput>,
                      _: NonNull<GCControllerButtonInput>,
                      code: GCKeyCode,
                      down: Bool| {
                    if let (Some(shared), Ok(code)) = (shared.upgrade(), u16::try_from(code)) {
                        shared.hub.key(Key::Key(code), down.as_bool());
                    }
                },
            );
            keys.setKeyChangedHandler(RcBlock::as_ptr(&changed));
        }
    }

    fn watch_mouse(self: &Arc<Self>, mouse: &GCMouse) {
        // SAFETY: documented calls on a live mouse. Setting a handler again replaces it.
        unsafe {
            mouse.setHandlerQueue(&self.queue);
            let Some(input) = mouse.mouseInput() else {
                return;
            };
            let shared = Arc::downgrade(self);
            let moved = RcBlock::new(move |_: NonNull<GCMouseInput>, x: f32, y: f32| {
                if let Some(shared) = shared.upgrade()
                    && shared.hub.mouse_moved(x, y)
                {
                    shared.step_mouse_later();
                }
            });
            input.setMouseMovedHandler(RcBlock::as_ptr(&moved));
            for (key, button) in [
                (Key::MouseLeft, Some(input.leftButton())),
                (Key::MouseRight, input.rightButton()),
                (Key::MouseMiddle, input.middleButton()),
            ] {
                let Some(button) = button else { continue };
                let shared = Arc::downgrade(self);
                let changed = RcBlock::new(
                    move |_: NonNull<GCControllerButtonInput>, _: f32, down: Bool| {
                        if let Some(shared) = shared.upgrade() {
                            shared.hub.key(key, down.as_bool());
                        }
                    },
                );
                button.setPressedChangedHandler(RcBlock::as_ptr(&changed));
            }
        }
    }

    fn step_mouse_later(self: &Arc<Self>) {
        let (shared, asked) = (Arc::downgrade(self), Instant::now());
        let step = move || {
            if let Some(shared) = shared.upgrade()
                && shared.hub.mouse_step(asked.elapsed())
            {
                shared.step_mouse_later();
            }
        };
        let when = DispatchTime::NOW.time(MOUSE_STEP.as_nanos() as i64);
        // Fails only for a time that cannot be expressed.
        let _ = self.queue.after(when, step);
    }

    /// Our app came to the front, or left it.
    fn moved_to(self: &Arc<Self>, front: bool) {
        self.front.store(front, SeqCst);
        if !self.background.load(SeqCst) {
            self.focus(front);
        }
    }
    fn focus(self: &Arc<Self>, focused: bool) {
        self.hub.set_focused(focused);
        self.post(Msg::Focus(focused));
        if focused {
            // Reports may have been left out in the meantime.
            for pad in &self.all_pads() {
                self.read_later(pad);
            }
        }
    }
}

fn light(controller: &GCController, player: Option<usize>) {
    // SAFETY: plain setters.
    unsafe {
        controller.setPlayerIndex(player.map_or(GCControllerPlayerIndex::IndexUnset, |p| {
            GCControllerPlayerIndex(p as isize)
        }));
        if let Some(light) = controller.light() {
            // One that waits is almost dark.
            let [r, g, b] = player.map_or([0.05, 0.05, 0.1], |p| {
                PLAYER_COLORS[p].map(|v| f32::from(v) / 255.)
            });
            light.setColor(&GCColor::initWithRed_green_blue(GCColor::alloc(), r, g, b));
        }
    }
}

/// Lets go of a controller we no longer listen to.
fn forget(pad: &Pad) {
    let controller = pad.controller.get();
    // SAFETY: null removes a handler. One report kept is how the framework hands a controller out.
    unsafe {
        if let Some(live) = &pad.live {
            live.get().setInputStateAvailableHandler(None);
            live.get().setInputStateQueueDepth(1);
        } else if let Some(gamepad) = controller.extendedGamepad() {
            gamepad.setValueChangedHandler(null_mut());
        }
        controller.setPlayerIndex(GCControllerPlayerIndex::IndexUnset);
    }
}

impl Native {
    /// With every reader there is.
    pub fn start(input: Arc<Input>, options: Options) -> Self {
        Self::start_with(input, options, Readers::default())
    }
    pub fn start_with(input: Arc<Input>, options: Options, readers: Readers) -> Self {
        let shared = Arc::new(Shared {
            hub: Arc::new(Hub::new(input.clone())),
            haptics: Haptics::new(),
            queue: mac::fast_queue("hn-input.reports"),
            pads: Mutex::default(),
            told: Mutex::default(),
            turn: Mutex::default(),
            lit: Mutex::default(),
            front: AtomicBool::new(true),
            background: AtomicBool::new(options.background),
            awaited: AtomicBool::new(false),
            runner: OnceLock::new(),
        });
        input.set_motor_sink(Some(Box::new(Sink(Arc::downgrade(&shared)))));
        let weak = Arc::downgrade(&shared);
        shared.hub.set_seat_listener(Some(Arc::new(move |_| {
            if let Some(shared) = weak.upgrade() {
                shared.seats();
            }
        })));
        let (weak, queue) = (Arc::downgrade(&shared.hub), shared.queue.clone());
        shared.hub.keep_taps(Some(Box::new(move |time| {
            let hub = weak.clone();
            let when = DispatchTime::NOW.time(time.as_nanos() as i64);
            // Fails only for a time that cannot be expressed.
            let _ = queue.after(when, move || {
                if let Some(hub) = hub.upgrade() {
                    hub.let_taps_go();
                }
            });
        })));
        shared.look_at_batteries_later();
        let runner = (readers != Readers::NONE).then(|| {
            let weak = Arc::downgrade(&shared);
            let which = Which {
                hid: readers.hid,
                usb: readers.usb,
                bluetooth: readers.bluetooth,
            };
            let runner = Runner::start(
                shared.hub.clone(),
                which,
                Box::new(move |told| {
                    if let Some(shared) = weak.upgrade() {
                        shared.told(told);
                    }
                }),
            );
            let _ = shared.runner.set(Box::new(runner.poster()));
            runner
        });
        let mut this = Self {
            runner,
            shared,
            watching: vec![],
            keyboard: options.keyboard_player.is_some(),
            classic: RefCell::new(Classic::new()),
            listening: Cell::new(false),
            wireless: Cell::new(false),
            bluetooth_reader: readers.bluetooth,
            pairs_switch_2: Cell::new(false),
        };
        // SAFETY: documented calls. The objects in the announcements are of the class their names promise.
        unsafe {
            GCController::setShouldMonitorBackgroundEvents(options.background);
            this.watch(
                GCControllerDidConnectNotification,
                |shared, c: &GCController| shared.connect(c),
            );
            this.watch(
                GCControllerDidDisconnectNotification,
                |shared, c: &GCController| shared.disconnect(c),
            );
            for controller in GCController::controllers() {
                this.shared.connect(&controller);
            }
            this.shared.post(Msg::AllListed);
            // AppKit's names, so that this crate need not bring AppKit into tools without a window.
            let (front, back) = (
                ns_string!("NSApplicationDidBecomeActiveNotification"),
                ns_string!("NSApplicationDidResignActiveNotification"),
            );
            this.watch(front, |shared, _: &AnyObject| shared.moved_to(true));
            this.watch(back, |shared, _: &AnyObject| shared.moved_to(false));
            if this.keyboard {
                this.watch(
                    GCKeyboardDidConnectNotification,
                    |shared, _: &GCKeyboard| shared.watch_keyboard(),
                );
                this.watch(
                    GCKeyboardDidDisconnectNotification,
                    |shared, _: &GCKeyboard| shared.watch_keyboard(),
                );
                this.watch(GCMouseDidConnectNotification, |shared, mouse: &GCMouse| {
                    shared.watch_mouse(mouse)
                });
                this.shared.hub.set_keyboard_player(options.keyboard_player);
                this.shared.watch_keyboard();
                for mouse in GCMouse::mice() {
                    this.shared.watch_mouse(&mouse);
                }
            }
        }
        this
    }

    /// For settings: the controllers that are there, changing players' places, whose keyboard it is.
    pub fn hub(&self) -> &Hub {
        &self.shared.hub
    }

    /// Whether controllers count while another app is in front: only where a press is needed to come back, or while a new
    /// controller is being connected in the Mac's own settings. Never during play.
    pub fn set_background(&self, on: bool) {
        if self.shared.background.swap(on, SeqCst) == on {
            return;
        }
        // SAFETY: a plain setter, on the main thread as everything here.
        unsafe { GCController::setShouldMonitorBackgroundEvents(on) };
        if !self.is_in_front() {
            self.shared.focus(on);
        }
    }
    /// Whether our app is the one in front, as far as macOS has said.
    pub fn is_in_front(&self) -> bool {
        self.shared.front.load(SeqCst)
    }

    // This public call gives us no identity or success signal. Only the hub can report arrival.
    fn wireless(&self, on: bool) {
        const TRY_WIRELESS: bool = true;
        if !TRY_WIRELESS || self.wireless.replace(on) == on {
            return;
        }
        // SAFETY: on the main thread of the entitled app after authorization. No callback is retained.
        unsafe {
            if on {
                GCController::startWirelessControllerDiscoveryWithCompletionHandler(None);
            } else {
                GCController::stopWirelessControllerDiscovery();
            }
        }
    }
    /// Does what a [`Pairing`](crate::pairing::Pairing) guide or its [`Finder`](crate::finding::Finder) asks for.
    pub fn carry_out(&self, effect: Effect) {
        if !self.bluetooth_reader || effect == Effect::Listen && !self.is_in_front() {
            return;
        }
        if matches!(
            effect,
            Effect::Search | Effect::Pair(_) | Effect::Call | Effect::Wireless(true)
        ) && (!self.listening.get() || !self.is_in_front() || !mac::is_allowed())
        {
            return;
        }
        let classic = || self.classic.borrow_mut();
        match effect {
            Effect::Listen => {
                self.listening.set(true);
                self.shared.post(Msg::Guide(true));
            }
            Effect::Search => classic().search(true),
            Effect::StopSearch => classic().search(false),
            Effect::Pair(spot) => {
                let switch_2 = mac::switch_2_callers().iter().any(|c| c.spot == spot);
                self.pairs_switch_2.set(switch_2);
                match switch_2 {
                    true => self.shared.post(Msg::Allow(Some(spot))),
                    false => classic().pair(spot),
                }
            }
            Effect::Call => classic().call(),
            Effect::GiveUp => {
                self.shared.post(Msg::Allow(None));
                classic().give_up();
            }
            Effect::StopLooking => {
                self.wireless(false);
                self.listening.set(false);
                classic().stop();
                self.shared.post(Msg::Guide(false));
            }
            Effect::Wireless(on) => self.wireless(on),
        }
    }
    /// What Bluetooth hears, for the guide. Call it at every turn while the guide is open: the search goes on by it.
    pub fn air(&self, joined: bool, wanted: Discovery) -> Heard {
        if !self.bluetooth_reader {
            return Heard::default();
        }
        let running = self.listening.get().then(|| Discovery {
            classic: self.classic.borrow().searching(),
            wireless: self.wireless.get(),
        });
        for change in wanted.reconcile(running, self.is_in_front()) {
            self.carry_out(change);
        }
        if !self.listening.get() || !self.is_in_front() {
            return Heard::default();
        }
        let (mut callers, pair, listed) = self.classic.borrow_mut().look(joined);
        callers.extend(mac::switch_2_callers());
        Heard {
            callers,
            // For these there is no word of its own: they come, or they do not.
            pair: match self.pairs_switch_2.get() {
                true => Pair::Busy,
                false => pair,
            },
            listed,
        }
    }
    /// What is known of the Mac's Bluetooth, for the guide.
    pub fn bluetooth(&self) -> Bluetooth {
        mac::bluetooth_state()
    }
    /// While a match is on nothing is searched for that nobody misses, and motors stay ready.
    pub fn set_in_match(&self, on: bool) {
        self.shared.haptics.set_in_match(on);
        self.shared.post(Msg::Match(on));
    }
    /// Somebody's controller is not there: wireless ones are listened for more, also while others play.
    pub fn set_awaited(&self, on: bool) {
        if self.shared.awaited.swap(on, SeqCst) != on {
            self.shared.post(Msg::Awaited(on));
        }
    }

    /// # Safety
    /// The announcement called `name` carries a `T`.
    unsafe fn watch<T: Message + 'static>(&mut self, name: &NSString, act: fn(&Arc<Shared>, &T)) {
        let shared: Weak<Shared> = Arc::downgrade(&self.shared);
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            // SAFETY: the notification is live during the call, and the caller promised the class of its object.
            let object = unsafe { note.as_ref() }.object();
            if let (Some(shared), Some(object)) = (shared.upgrade(), object) {
                act(&shared, unsafe { &*Retained::as_ptr(&object).cast::<T>() });
            }
        });
        // SAFETY: without a queue the block runs on the thread that announces, so it need not be sendable.
        let token = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                None,
                &block,
            )
        };
        self.watching.push(token);
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        self.wireless(false);
        // SAFETY: tokens from the same centre; null removes a handler.
        unsafe {
            for token in &self.watching {
                NSNotificationCenter::defaultCenter().removeObserver((**token).as_ref());
            }
            if self.keyboard {
                if let Some(keys) = GCKeyboard::coalescedKeyboard().and_then(|k| k.keyboardInput())
                {
                    keys.setKeyChangedHandler(null_mut());
                }
                for input in GCMouse::mice().iter().filter_map(|m| m.mouseInput()) {
                    input.setMouseMovedHandler(null_mut());
                }
            }
        }
        // Its controllers are silenced and leave the hub.
        self.runner = None;
        let turn = lock(&self.shared.turn);
        let pads = std::mem::take(&mut *self.shared.pads());
        for pad in pads {
            forget(&pad);
            let id = lock(&pad.hub).take();
            if let Some(id) = id {
                self.shared.hub.disconnect(id);
            }
        }
        drop(turn);
        self.shared.hub.set_seat_listener(None);
        self.shared.hub.keep_taps(None);
        self.shared.hub.keyboard_there(false);
        self.shared.haptics.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bottom button is A on an Xbox controller and B on a Nintendo one. Both must arrive as XInput's A.
    #[test]
    fn nintendo_buttons_go_by_place() {
        for category in [
            "Switch Pro Controller",
            "Nintendo Switch Joy-Con (L/R)",
            "Nintendo Switch Joy-Con (L)",
        ] {
            assert!(has_nintendo_letters(category), "{category}");
        }
        for category in ["Xbox One", "DualSense", "DualShock 4", "MFi", "HID"] {
            assert!(!has_nintendo_letters(category), "{category}");
        }
        // Printed letter, place as XInput names it.
        for (letter, place) in [
            (button::B, button::A),
            (button::A, button::B),
            (button::Y, button::X),
            (button::X, button::Y),
        ] {
            assert_eq!(by_place(letter, true), place);
            assert_eq!(by_place(letter, false), letter);
        }
        let all = button::A | button::X | button::START | button::UP;
        assert_eq!(
            by_place(all, true),
            button::B | button::Y | button::START | button::UP
        );
    }

    #[test]
    fn a_battery_that_knows_nothing_is_none() {
        assert_eq!(battery(0., GCDeviceBatteryState::Unknown), None);
        assert_eq!(battery(-1., GCDeviceBatteryState::Discharging), None);
        let some = |level, charging| Some(Battery { level, charging });
        assert_eq!(
            battery(0.5, GCDeviceBatteryState::Discharging),
            some(0.5, false)
        );
        assert_eq!(battery(1., GCDeviceBatteryState::Full), some(1., true));
    }

    /// The way every real controller is read. Without hardware the framework's state has no elements, and is at rest.
    #[test]
    fn a_state_without_elements_is_at_rest() {
        // SAFETY: documented calls.
        let state = unsafe {
            GCController::controllerWithExtendedGamepad()
                .input()
                .capture()
        };
        assert_eq!(read_state(&state, true), RawPad::default());
    }
}
