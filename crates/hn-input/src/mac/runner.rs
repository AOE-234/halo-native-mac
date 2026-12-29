//! One thread that owns every controller of ours: finds them, starts them, moves their bytes, and tells the
//! [`Hub`](crate::Hub) what they do. It sleeps until something happens, so without such a controller it costs nothing.
//!
//! Everything reaches it as a [`Msg`]. Callbacks of IOKit and the queues of IOUSBHost and CoreBluetooth only leave one,
//! so nothing here is ever called while it is in the middle of something else.
use super::{
    ble::{Need, Radio},
    cf::{self, Owned, Service, cf as raw},
    hid::Device,
    usb::{self, Look},
};
use crate::{
    DeviceId, DeviceInfo, Hub, Join, Kind, Motors, PLAYERS, RawPad, Transport,
    arbiter::{self, Arbiter, Learned, Listed, Seen},
    button,
    finding::Spot,
    proto::{
        Buzz, Driver, Half, Out, Send as Packet, TICK, ds3,
        erm::Route,
        gc_adapter::{self, PORTS},
        gip::Gip,
        hid::{Descriptor, Hid},
        joycons::{Change, JoyCons, PadKey},
        steam::{self, Steam},
        switch1::Switch1,
        switch2::{self, Link, Switch2},
        xusb::Xusb,
    },
    seating::Table,
};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{ClassType, encode::RefEncode, msg_send, rc::autoreleasepool, runtime::AnyObject};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSNumber, NSString, NSUserDefaults, ns_string,
};
use objc2_game_controller::GCController;
use std::{
    cell::Cell,
    collections::HashMap,
    ffi::{CStr, c_void},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, Once, PoisonError, Weak,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub enum Msg {
    Found(Owned),
    Lost(u64),
    UsbFound(u64),
    /// A report over HID or Bluetooth.
    Report(u64, Vec<u8>),
    /// An answer to a command over Bluetooth.
    Answer(u64, Vec<u8>),
    /// A packet of a USB interface. `None`: it is gone.
    Usb(u64, Option<Vec<u8>>),
    /// A Switch 2 controller is ready to talk over Bluetooth.
    Air(u64, Box<Switch2>),
    Gone(u64),
    Seats(Table),
    Motors(usize, Motors),
    /// What Apple's framework lists now, with the hub's number of those that are read.
    Listed(Vec<(Listed, Option<DeviceId>)>),
    /// Everything it had when we began has been told.
    AllListed,
    Focus(bool),
    /// The guide is open: the player expects to be asked about Bluetooth, and new Switch 2 controllers are noted.
    Guide(bool),
    /// This new Switch 2 controller may be paired.
    Allow(Option<Spot>),
    Match(bool),
    /// A player's controller is not there.
    Awaited(bool),
    Stop,
}

/// Where the thread takes its messages from.
pub struct Inbox {
    messages: Mutex<Vec<Msg>>,
    /// Its run loop and the source that wakes it.
    awake: Mutex<Option<(Owned, Owned)>>,
    ended: Mutex<bool>,
    end: Condvar,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Inbox {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            messages: Mutex::default(),
            awake: Mutex::default(),
            ended: Mutex::new(false),
            end: Condvar::new(),
        })
    }
    pub fn post(&self, msg: Msg) {
        if *lock(&self.ended) {
            return;
        }
        lock(&self.messages).push(msg);
        if let Some((run_loop, source)) = &*lock(&self.awake) {
            // SAFETY: both live, and both functions may be called from any thread.
            unsafe {
                cf::CFRunLoopSourceSignal(source.get());
                cf::CFRunLoopWakeUp(run_loop.get());
            }
        }
    }
    fn take(&self) -> Vec<Msg> {
        std::mem::take(&mut lock(&self.messages))
    }
    /// True when the thread has ended in time.
    fn wait(&self, time: Duration) -> bool {
        let ended = self
            .end
            .wait_timeout_while(lock(&self.ended), time, |ended| !*ended);
        *ended.unwrap_or_else(PoisonError::into_inner).0
    }
}

/// A number for a connection that has none of its own. macOS's numbers for devices are far smaller.
pub fn new_link() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 63);
    NEXT.fetch_add(1, Relaxed)
}

/// A serial queue for what a player feels.
pub fn fast_queue(label: &str) -> DispatchRetained<DispatchQueue> {
    unsafe extern "C" {
        fn dispatch_queue_attr_make_with_qos_class(
            attr: *const DispatchQueueAttr,
            class: u32,
            priority: i32,
        ) -> *mut DispatchQueueAttr;
    }
    // SAFETY: null stands for a serial queue. The result is a new object of ours, or one that is never freed.
    let attr = unsafe {
        let attr =
            dispatch_queue_attr_make_with_qos_class(std::ptr::null(), cf::USER_INTERACTIVE, 0);
        std::ptr::NonNull::new(attr).map(|a| DispatchRetained::from_raw(a))
    };
    DispatchQueue::new(label, attr.as_deref())
}

/// What the thread tells the part that has Apple's controllers.
#[derive(Default)]
pub struct Told {
    /// Apple's controllers that are read here and must not be read there, by [`Listed::id`].
    pub unread: Vec<u64>,
    /// Controllers read there whose motors are driven here.
    pub shaken: Vec<DeviceId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Which {
    pub hid: bool,
    pub usb: bool,
    pub bluetooth: bool,
}

/// What the runs before this one learned, for the life of the program: the lobby has a run of its own after each match.
static LEARNED: Mutex<Learned> = Mutex::new(Learned::NOTHING);

pub struct Runner {
    inbox: Arc<Inbox>,
    _quiet: Arc<dyn Fn() + Send + Sync>,
    thread: Option<JoinHandle<()>>,
}
impl Runner {
    pub fn start(hub: Arc<Hub>, which: Which, told: Box<dyn Fn(Told) + Send>) -> Self {
        let inbox = Inbox::new();
        let quiet: Arc<dyn Fn() + Send + Sync> = Arc::new({
            let inbox = inbox.clone();
            move || {
                inbox.post(Msg::Stop);
                inbox.wait(Duration::from_millis(500));
            }
        });
        at_exit(&quiet);
        let own = inbox.clone();
        let thread = std::thread::Builder::new()
            .name("hn-input.controllers".into())
            .spawn(move || {
                // SAFETY: about this thread only.
                unsafe { cf::pthread_set_qos_class_self_np(cf::USER_INTERACTIVE, 0) };
                autoreleasepool(|_| {
                    let mut machine = Machine::new(own.clone(), hub, told);
                    machine.arbiter.learned = lock(&LEARNED).clone();
                    machine.run(which);
                });
                *lock(&own.ended) = true;
                own.end.notify_all();
            });
        Self {
            inbox,
            _quiet: quiet,
            // Without a thread there is only what Apple's framework reads.
            thread: thread.ok(),
        }
    }
    pub fn poster(&self) -> impl Fn(Msg) + Send + Sync + 'static {
        let inbox = self.inbox.clone();
        move |msg| inbox.post(msg)
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        self.inbox.post(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// These controllers go on shaking, and a Steam Controller stays silent for the desktop, if nobody tells them that the
/// game is over. An app that quits does not drop what `main` holds, so `f` is called at a normal exit if it is still
/// there. **A game that stops itself ends with `_exit`, which skips this**: then nobody tells them.
pub fn at_exit(f: &Arc<dyn Fn() + Send + Sync>) {
    static ALL: Mutex<Vec<Weak<dyn Fn() + Send + Sync>>> = Mutex::new(vec![]);
    static ONCE: Once = Once::new();
    extern "C" fn quit() {
        let all: Vec<_> = lock(&ALL).drain(..).filter_map(|f| f.upgrade()).collect();
        all.iter().for_each(|f| f());
    }
    // SAFETY: a function without conditions.
    ONCE.call_once(|| unsafe {
        cf::atexit(quit);
    });
    let mut all = lock(&ALL);
    all.retain(|f| f.strong_count() > 0);
    all.push(Arc::downgrade(f));
}

/// A HID device that may be a controller.
struct Entry {
    device: Device,
    seen: Seen,
    descriptor: Descriptor,
    transport: Transport,
    serial: Option<String>,
    location: i64,
    /// Reads it while it belongs to Apple's framework, for its presses only.
    watch: Option<Box<dyn Driver>>,
    down: u16,
    /// Not to be tried before this. `None`: never again.
    retry: Option<Duration>,
}

enum Way {
    Hid,
    Usb(usb::Conn),
    /// A Switch 2 controller by cable: reports over HID, commands over a USB interface.
    Both(usb::Conn),
    /// A socket of this GameCube adapter.
    Port(u64, usize),
    Air,
}
/// Nintendo's adapter: the controllers in its sockets, each a [`Conn`] of its own, and which of them shake.
#[derive(Default)]
struct Adapter {
    links: [Option<u64>; PORTS],
    shaking: Cell<[bool; PORTS]>,
}
/// A controller of ours.
struct Conn {
    driver: Box<dyn Driver>,
    way: Way,
    name: String,
    transport: Transport,
    serial: Option<String>,
    join: Join,
    device: Option<DeviceId>,
    last: RawPad,
    /// What its driver was told last.
    player: Option<Option<usize>>,
}
/// The motors of a controller that Apple's framework reads.
struct Shaker {
    device: DeviceId,
    route: Route,
    bluetooth: bool,
    counter: u8,
    buzz: Buzz,
}
impl Shaker {
    /// Told to be still, before it is left alone.
    fn still(&self) -> Packet {
        let counter = self.counter.wrapping_add(1);
        Packet::Report(
            self.route
                .packet(self.bluetooth, counter, Motors::default()),
        )
    }
}
struct Opening {
    due: Duration,
    tries: u8,
    link: u64,
    what: What,
}
#[derive(Clone, Copy)]
enum What {
    Xbox { configured: bool },
    Commands,
}

struct Machine {
    inbox: Arc<Inbox>,
    hub: Arc<Hub>,
    told: Box<dyn Fn(Told) + Send>,
    began: Instant,
    entries: HashMap<u64, Entry>,
    conns: HashMap<u64, Conn>,
    adapters: HashMap<u64, Adapter>,
    joys: JoyCons,
    joy_devices: HashMap<PadKey, DeviceId>,
    /// Which pad each Joy-Con is in.
    joy_pads: HashMap<u64, PadKey>,
    arbiter: Arbiter,
    listed: Vec<(Listed, Option<DeviceId>)>,
    last_told: (Vec<u64>, Vec<DeviceId>),
    shakers: HashMap<u64, Shaker>,
    openings: Vec<Opening>,
    table: Table,
    wanted: [Motors; PLAYERS],
    focused: bool,
    radio: Option<Radio>,
    guide: bool,
    in_match: bool,
    /// This program is a match: also while its menu is open.
    had_match: bool,
    awaited: bool,
    decide_at: Option<Duration>,
    ticked: Duration,
    /// When it was last decided who reads what.
    looked: Duration,
}

/// `IOHIDDeviceRef`, for a method that wants one.
#[repr(C)]
struct HidRef([u8; 0]);
// SAFETY: this is how the compiler writes the type of a pointer to it.
unsafe impl RefEncode for HidRef {
    const ENCODING_REF: objc2::Encoding =
        objc2::Encoding::Pointer(&objc2::Encoding::Struct("__IOHIDDevice", &[]));
}
/// Whether Apple's framework says that it reads such a device.
///
/// # Safety
/// `device` is a live `IOHIDDeviceRef`.
unsafe fn is_promised(device: cf::CFTypeRef) -> bool {
    let device: *const HidRef = device.cast();
    // SAFETY: the header's signature.
    unsafe { msg_send![GCController::class(), supportsHIDDevice: device] }
}

/// Serial numbers tell controllers apart, but many copies have the same filler.
fn usable(serial: String) -> Option<String> {
    let plain: String = serial
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_lowercase();
    let first = plain.chars().next()?;
    (plain.len() >= 8 && plain.chars().any(|c| c != first)).then_some(plain)
}

/// How often a wired Xbox controller is looked at, a tenth of a second apart.
const LOOKS: u8 = 10;
/// One that was ours before is looked at from the start, and not for a shorter time than any other: a match that is just
/// ending may still have it.
const LOOKS_AGAIN: u8 = 30;

impl Machine {
    fn new(inbox: Arc<Inbox>, hub: Arc<Hub>, told: Box<dyn Fn(Told) + Send>) -> Self {
        Self {
            inbox,
            hub,
            told,
            began: Instant::now(),
            entries: HashMap::new(),
            conns: HashMap::new(),
            adapters: HashMap::new(),
            joys: JoyCons::with_partners(partners()),
            joy_devices: HashMap::new(),
            joy_pads: HashMap::new(),
            arbiter: Arbiter::default(),
            listed: vec![],
            last_told: Default::default(),
            shakers: HashMap::new(),
            openings: vec![],
            table: [None; PLAYERS],
            wanted: [Motors::default(); PLAYERS],
            focused: true,
            radio: None,
            guide: false,
            in_match: false,
            had_match: false,
            awaited: false,
            decide_at: None,
            ticked: Duration::ZERO,
            looked: Duration::ZERO,
        }
    }
    fn now(&self) -> Duration {
        self.began.elapsed()
    }

    fn run(mut self, which: Which) {
        unsafe extern "C" fn nothing(_: *mut c_void) {}
        let context = cf::SourceContext {
            version: 0,
            info: std::ptr::null_mut(),
            unused: [std::ptr::null(); 7],
            perform: nothing,
        };
        // SAFETY: this thread's own run loop. The source only wakes it.
        let (run_loop, source) = unsafe {
            let run_loop = cf::CFRunLoopGetCurrent();
            let Some(source) =
                Owned::created(cf::CFRunLoopSourceCreate(std::ptr::null(), 0, &context))
            else {
                return;
            };
            cf::CFRunLoopAddSource(run_loop, source.get(), cf::kCFRunLoopDefaultMode);
            (Owned::retained(run_loop), source)
        };
        *lock(&self.inbox.awake) = Some((run_loop.clone(), source.clone()));
        let watching = (
            which.hid.then(|| HidWatch::new(&self.inbox)),
            which.usb.then(|| UsbWatch::new(&self.inbox)),
        );
        self.radio = which.bluetooth.then(|| Radio::new(self.inbox.clone()));

        let mut stop = false;
        while !stop {
            stop = autoreleasepool(|_| {
                for msg in self.inbox.take() {
                    if matches!(msg, Msg::Stop) {
                        return true;
                    }
                    self.deal(msg);
                }
                self.tick();
                // SAFETY: this thread's run loop. It returns after one callback at the latest.
                unsafe { cf::CFRunLoopRunInMode(cf::kCFRunLoopDefaultMode, self.sleep(), 1) };
                false
            });
        }
        *lock(&self.inbox.awake) = None;
        drop(watching);
        *lock(&LEARNED) = self.arbiter.learned.clone();
        self.finish();
        // SAFETY: as above.
        unsafe {
            cf::CFRunLoopRemoveSource(run_loop.get(), source.get(), cf::kCFRunLoopDefaultMode)
        };
    }
    /// Seconds until something has to be done without being asked.
    fn sleep(&self) -> f64 {
        let now = self.now();
        let busy = self.conns.values().any(|c| c.driver.busy())
            || self.shakers.values().any(|s| s.buzz.busy());
        let rhythm = if busy {
            Some(TICK)
        } else if self.conns.is_empty() && self.entries.is_empty() {
            None
        } else if self.conns.is_empty() && self.entries.values().all(|e| e.watch.is_none()) {
            // Only listed, and read by Apple's framework: nothing here that could fall silent.
            Some(Duration::from_secs(1))
        } else {
            Some(Duration::from_millis(250))
        };
        let next = rhythm.map(|r| self.ticked + r).into_iter();
        let next = next
            .chain(self.decide_at)
            .chain(self.openings.iter().map(|o| o.due))
            .min();
        next.map_or(3600., |at| at.saturating_sub(now).as_secs_f64())
    }

    fn deal(&mut self, msg: Msg) {
        let now = self.now();
        match msg {
            Msg::Found(device) => self.found(&device),
            Msg::Lost(link) => {
                self.gone(link);
                self.shakers.remove(&link);
                self.arbiter.learned.forget(link);
                if self.entries.remove(&link).is_some() {
                    self.decide();
                }
            }
            Msg::UsbFound(link) => {
                if !self.openings.iter().any(|o| o.link == link) && !self.conns.contains_key(&link)
                {
                    // macOS's own driver, if it wants it, has taken it by then. One that was ours before it did not want.
                    let (wait, tries) = match self.arbiter.learned.wired.contains(&link) {
                        true => (Duration::ZERO, LOOKS_AGAIN),
                        false => (Duration::from_millis(1500), LOOKS),
                    };
                    self.openings.push(Opening {
                        due: now + wait,
                        tries,
                        link,
                        what: What::Xbox { configured: false },
                    });
                }
            }
            Msg::Report(link, data) => {
                self.heard(link, &data);
                self.ports(link, &data);
                self.with(link, |driver, out| driver.report(now, &data, out));
            }
            Msg::Answer(link, data) => {
                self.with(link, |driver, out| driver.answer(now, &data, out))
            }
            Msg::Usb(link, Some(data)) => {
                match self.conns.get(&link).map(|c| matches!(c.way, Way::Both(_))) {
                    Some(true) => self.with(link, |driver, out| driver.answer(now, &data, out)),
                    Some(false) => self.with(link, |driver, out| driver.report(now, &data, out)),
                    None => {}
                }
            }
            // Only its commands ended: its reports go on until its HID side ends as well.
            Msg::Usb(link, None)
                if self
                    .conns
                    .get(&link)
                    .is_some_and(|c| matches!(c.way, Way::Both(_))) => {}
            Msg::Usb(link, None) => {
                // It is unplugged, or there were too many errors. One that has played is looked for once more.
                let played = self.conns.get(&link).is_some_and(|c| c.driver.heard());
                self.gone(link);
                self.arbiter.learned.forget(link);
                if played {
                    self.deal(Msg::UsbFound(link));
                }
            }
            Msg::Gone(link) => self.gone(link),
            Msg::Air(link, driver) => {
                let name = driver.kind().name().to_owned();
                self.connect(
                    link,
                    driver,
                    Way::Air,
                    name,
                    Transport::Bluetooth,
                    None,
                    Join::OnConnect,
                );
            }
            Msg::Seats(table) => {
                self.table = table;
                self.seat();
            }
            Msg::Motors(player, motors) => {
                self.wanted[player] = motors;
                let links: Vec<_> = self
                    .conns
                    .iter()
                    .filter(|(_, c)| c.player == Some(Some(player)))
                    .map(|(l, _)| *l)
                    .collect();
                for link in links {
                    self.with(link, |driver, out| {
                        driver.rumble(motors);
                        driver.tick(now, out);
                    });
                }
                let device = self.table[player];
                for s in self
                    .shakers
                    .values_mut()
                    .filter(|s| Some(s.device) == device)
                {
                    s.buzz.set(motors);
                }
                self.shake();
            }
            Msg::Listed(listed) => {
                self.listed = listed;
                self.decide();
            }
            Msg::AllListed => {
                self.arbiter.all_listed = true;
                self.decide();
            }
            Msg::Focus(focused) => {
                self.focused = focused;
                if focused {
                    // Some report only what changes. What they hold now is what they said last.
                    let focus = self.hub.focus();
                    for c in self.conns.values() {
                        if let Some(id) = c.device {
                            self.hub.report(id, c.last, focus);
                        }
                    }
                    for (pad, id) in &self.joy_devices {
                        if let Some(state) = self.joys.state(*pad) {
                            self.hub.report(*id, state, focus);
                        }
                    }
                }
            }
            Msg::Guide(open) => {
                self.guide = open;
                if let Some(radio) = self.radio.as_ref().filter(|_| open) {
                    radio.turn_on();
                }
                self.need();
            }
            Msg::Allow(spot) => {
                if let Some(radio) = &self.radio {
                    radio.allow(spot);
                }
            }
            Msg::Match(on) => {
                self.in_match = on;
                self.had_match |= on;
                self.joys.set_in_match(on);
                self.need();
            }
            Msg::Awaited(on) => {
                self.awaited = on;
                self.need();
            }
            Msg::Stop => {}
        }
    }
    fn need(&self) {
        if let Some(radio) = &self.radio {
            radio.need(Need {
                room: self.has_room(),
                ..self.needed()
            });
        }
    }
    /// A friend may join: a place is free, and this is no match, nor its menu.
    fn has_room(&self) -> bool {
        !self.had_match && self.table.iter().any(Option::is_none)
    }
    fn needed(&self) -> Need {
        Need {
            guide_open: self.guide,
            in_match: self.in_match,
            playing: self.table.iter().any(Option::is_some),
            awaited: self.awaited,
            // `need` adds the first, and the radio knows for how long the second.
            room: false,
            missing: false,
        }
    }

    /// Lets a driver work, and does what it says.
    fn with(&mut self, link: u64, f: impl FnOnce(&mut dyn Driver, &mut Out)) {
        let Some(conn) = self.conns.get_mut(&link) else {
            return;
        };
        let mut out = Out::default();
        f(&mut *conn.driver, &mut out);
        self.does(link, out);
    }
    fn does(&mut self, link: u64, out: Out) {
        for packet in out.send {
            self.send(link, packet);
        }
        if let Some(pad) = out.pad {
            self.pad(link, pad);
        }
        if let Some(half) = out.half {
            self.half(link, half);
        }
        if let Some(id) = self.device_of(link) {
            if let Some(motion) = out.motion {
                self.hub.set_motion(id, motion);
            }
            if out.battery.is_some() {
                self.hub.set_battery(id, out.battery);
            }
        }
        if out.gone {
            let receiver = self
                .entries
                .get(&link)
                .is_some_and(|e| e.seen.model == (steam::VENDOR, steam::RECEIVER));
            if receiver {
                // The receiver stays, and waits for the next one.
                if let Some(id) = self.conns.get_mut(&link).and_then(|c| c.device.take()) {
                    self.hub.disconnect(id);
                }
            } else {
                if let Some(e) = self.entries.get_mut(&link) {
                    e.retry = None;
                }
                self.gone(link);
            }
        }
    }
    fn send(&self, link: u64, packet: Packet) {
        let Some(conn) = self.conns.get(&link) else {
            return;
        };
        let hid = |packet| {
            if let Some(e) = self.entries.get(&link) {
                e.device.out.send(packet);
            }
        };
        match (&conn.way, packet) {
            (Way::Hid, packet) => hid(packet),
            (Way::Usb(usb), Packet::Report(data)) => usb.write(data, false),
            (Way::Usb(usb), Packet::Newest(data)) => usb.write(data, true),
            (Way::Usb(_), _) => {}
            (Way::Port(adapter, n), Packet::Newest(data)) => {
                if let (Some(a), Some(e)) = (self.adapters.get(adapter), self.entries.get(adapter))
                {
                    let mut all = a.shaking.get();
                    all[*n] = data != [0];
                    a.shaking.set(all);
                    e.device.out.send(Packet::Newest(gc_adapter::shake(all)));
                }
            }
            (Way::Port(..), _) => {}
            (Way::Both(usb), Packet::Command { bytes, .. }) => usb.write(bytes, false),
            (Way::Both(_), packet) => hid(packet),
            (Way::Air, packet) => {
                if let Some(radio) = &self.radio {
                    radio.send(link, packet);
                }
            }
        }
    }

    /// A GameCube adapter reports: whoever was plugged into it or out of it, and what each of them does.
    fn ports(&mut self, link: u64, data: &[u8]) {
        let (Some(adapter), Some(ports)) = (self.adapters.get(&link), gc_adapter::ports(data))
        else {
            return;
        };
        let (links, now) = (adapter.links, self.now());
        for (n, (known, share)) in links.into_iter().zip(ports).enumerate() {
            let there = match (known, share) {
                (Some(own), None) => {
                    self.gone(own);
                    None
                }
                (None, Some(share)) => {
                    let own = new_link();
                    let join = match gc_adapter::is_wireless(share) {
                        true => Join::OnPress,
                        false => Join::OnConnect,
                    };
                    let driver = Box::new(gc_adapter::Port::default());
                    let (way, name) = (Way::Port(link, n), Kind::GameCube.name().to_owned());
                    self.connect(own, driver, way, name, Transport::Usb, None, join);
                    Some(own)
                }
                (known, _) => known,
            };
            if let Some(adapter) = self.adapters.get_mut(&link) {
                adapter.links[n] = there;
            }
            if let (Some(own), Some(share)) = (there, share) {
                self.with(own, |driver, out| driver.report(now, share, out));
            }
        }
    }

    #[allow(clippy::too_many_arguments)] // a list of what a connection is
    fn connect(
        &mut self,
        link: u64,
        driver: Box<dyn Driver>,
        way: Way,
        name: String,
        transport: Transport,
        serial: Option<String>,
        join: Join,
    ) {
        let conn = Conn {
            driver,
            way,
            name,
            transport,
            serial,
            join,
            device: None,
            last: RawPad::default(),
            player: None,
        };
        self.conns.insert(link, conn);
        let now = self.now();
        self.with(link, |driver, out| driver.start(now, out));
    }
    fn device_of(&self, link: u64) -> Option<DeviceId> {
        match self.joy_pads.get(&link) {
            Some(pad) => self.joy_devices.get(pad).copied(),
            None => self.conns.get(&link)?.device,
        }
    }
    fn id_of(&self, link: u64) -> Option<String> {
        let conn = self.conns.get(&link)?;
        conn.driver
            .id()
            .and_then(usable)
            .or_else(|| conn.serial.clone())
    }
    /// The same controller over another way: plugged in while it plays over Bluetooth, for instance. By cable it stays.
    fn twin(&mut self, link: u64) -> bool {
        let Some(id) = self.id_of(link) else {
            return false;
        };
        let Some(conn) = self.conns.get(&link) else {
            return false;
        };
        let (kind, cable) = (conn.driver.kind(), conn.transport == Transport::Usb);
        let same = self.conns.iter().find(|(l, c)| {
            **l != link
                && c.driver.kind() == kind
                && c.driver.heard()
                && self.id_of(**l).as_deref() == Some(id.as_str())
        });
        let Some((other, c)) = same.map(|(l, c)| (*l, c)) else {
            return false;
        };
        if c.transport == Transport::Usb && !cable {
            return true;
        }
        if cable && c.transport == Transport::Bluetooth && matches!(c.way, Way::Air) {
            self.gone(other);
        }
        false
    }

    fn pad(&mut self, link: u64, pad: RawPad) {
        let id = match self.conns.get(&link) {
            None => return,
            Some(conn) => conn.device,
        };
        let id = match id {
            Some(id) => id,
            None => {
                if self.twin(link) {
                    return;
                }
                let ids = self.id_of(link).into_iter().collect();
                let Some(conn) = self.conns.get_mut(&link) else {
                    return;
                };
                let id = self.hub.connect_device(DeviceInfo {
                    name: conn.name.clone(),
                    kind: conn.driver.kind(),
                    transport: conn.transport,
                    ids,
                    can_rumble: conn.driver.can_rumble(),
                    rest: conn.driver.rest(),
                    join: conn.join,
                });
                conn.device = Some(id);
                self.hub.admit(id);
                self.seat();
                id
            }
        };
        if let Some(conn) = self.conns.get_mut(&link) {
            conn.last = pad;
        }
        self.hub.report(id, pad, self.hub.focus());
    }

    fn half(&mut self, link: u64, half: Half) {
        if !self.joy_pads.contains_key(&link) && self.twin(link) {
            return;
        }
        let id = self.id_of(link);
        let Some(conn) = self.conns.get(&link) else {
            return;
        };
        let two = matches!(conn.driver.kind(), Kind::JoyCon2Left | Kind::JoyCon2Right);
        let now = self.now();
        let known = self.joys.partners().len();
        let last = self.joys.partners().last().cloned();
        let (pad, changes) = self.joys.update(link, two, id.as_deref(), half, now);
        self.joy_pads.insert(link, pad);
        if self.joys.partners().len() != known || self.joys.partners().last() != last.as_ref() {
            keep_partners(self.joys.partners());
        }
        if !changes.is_empty() {
            self.changed(changes);
        }
        let Some(&device) = self.joy_devices.get(&pad) else {
            return;
        };
        if let Some(state) = self.joys.state(pad) {
            self.hub.report(device, state, self.hub.focus());
        }
        if let Some(motion) = self.joys.motion(pad) {
            self.hub.set_motion(device, motion);
        }
    }
    fn changed(&mut self, changes: Vec<Change>) {
        let focus = self.hub.focus();
        // Those that go first: whoever takes their half over gets the place.
        for change in &changes {
            if let Change::Gone(pad) = change
                && let Some(id) = self.joy_devices.remove(pad)
            {
                self.hub.disconnect(id);
            }
        }
        for change in changes {
            let (Change::New(pad) | Change::Renamed(pad)) = change else {
                continue;
            };
            let links = self.joys.links(pad);
            let transport = links
                .first()
                .and_then(|l| self.conns.get(l))
                .map_or(Transport::Unknown, |c| c.transport);
            let info = DeviceInfo {
                name: self.joys.name(pad).to_owned(),
                kind: self.joys.kind(pad),
                transport,
                ids: self.joys.ids(pad),
                can_rumble: true,
                rest: self.joys.rest(pad),
                join: Join::OnConnect,
            };
            for link in links {
                self.joy_pads.insert(link, pad);
            }
            match self.joy_devices.get(&pad) {
                Some(id) => self.hub.rename(*id, info),
                None => {
                    let id = self.hub.connect_device(info);
                    self.joy_devices.insert(pad, id);
                    self.hub.admit(id);
                }
            }
            if let (Some(id), Some(state)) = (self.joy_devices.get(&pad), self.joys.state(pad)) {
                self.hub.report(*id, state, focus);
            }
        }
        self.seat();
    }

    /// Tells every driver whose player has changed.
    fn seat(&mut self) {
        // The hub's own table: a message about an older one may still be on its way.
        self.table = self.hub.seats();
        let now = self.now();
        let links: Vec<_> = self.conns.keys().copied().collect();
        for link in links {
            let Some(device) = self.device_of(link) else {
                continue;
            };
            let player = self.table.iter().position(|d| *d == Some(device));
            let Some(conn) = self
                .conns
                .get_mut(&link)
                .filter(|c| c.player != Some(player))
            else {
                continue;
            };
            conn.player = Some(player);
            let motors = player.map_or(Motors::default(), |p| self.wanted[p]);
            self.with(link, |driver, out| {
                driver.seat(player, out);
                driver.rumble(motors);
                driver.tick(now, out);
            });
        }
        for s in self.shakers.values_mut() {
            let player = self.table.iter().position(|d| *d == Some(s.device));
            s.buzz
                .set(player.map_or(Motors::default(), |p| self.wanted[p]));
        }
        self.need();
    }

    /// A controller of ours is gone, or no longer ours.
    fn gone(&mut self, link: u64) {
        if let Some(adapter) = self.adapters.remove(&link) {
            adapter
                .links
                .into_iter()
                .flatten()
                .for_each(|own| self.gone(own));
        }
        if self.joy_pads.remove(&link).is_some()
            && let Some(change) = self.joys.remove(link)
        {
            self.changed(vec![change]);
        }
        let Some(conn) = self.conns.remove(&link) else {
            return;
        };
        if let Some(id) = conn.device {
            self.hub.disconnect(id);
        }
        if matches!(conn.way, Way::Air)
            && let Some(radio) = &self.radio
        {
            radio.drop_link(link);
        }
        self.seat();
    }

    fn found(&mut self, object: &Owned) {
        // SAFETY: IOKit gave us a live device.
        let device = unsafe { Device::new(object.get()) };
        let link = device.link;
        // Apple's own copies of controllers it reads.
        if link == 0
            || self.entries.contains_key(&link)
            || device.number(ns_string!("GCSyntheticDevice")) != 0
        {
            return;
        }
        let model = (
            device.number(ns_string!("VendorID")) as u16,
            device.number(ns_string!("ProductID")) as u16,
        );
        let descriptor = Descriptor::parse(&device.descriptor());
        let transport = device.transport();
        let steam = model.0 == steam::VENDOR
            && matches!(model.1, steam::WIRED | steam::RECEIVER | steam::BLUETOOTH);
        if steam {
            let ignored = std::env::var("SDL_GAMECONTROLLER_IGNORE_DEVICES");
            let page = descriptor
                .collections
                .iter()
                .any(|(page, _)| *page == steam::PAGE);
            if !page || ignored.is_ok_and(|list| steam::is_listed(&list, model.0, model.1)) {
                return;
            }
        } else if !descriptor.is_gamepad() && model != gc_adapter::MODEL {
            return;
        }
        let own = steam
            || model == gc_adapter::MODEL
            || model == (ds3::VENDOR, ds3::PRODUCT) && transport == Transport::Usb;
        let composite = descriptor
            .collections
            .iter()
            .any(|c| matches!(c, (1, 2 | 6)));
        let seen = Seen {
            link,
            model,
            name: device
                .text(ns_string!("Product"))
                .unwrap_or_else(|| "Controller".into()),
            own,
            // SAFETY: a live device.
            promised: !own && unsafe { is_promised(object.get()) },
            simulated: device.number(ns_string!("HIDVirtualDevice")) != 0,
            composite,
            came: self.now(),
            sides: match model {
                (0x057e, 0x2006) => 1,
                (0x057e, 0x2007) => 2,
                _ => 0,
            },
            ..Seen::default()
        };
        let entry = Entry {
            serial: device.text(ns_string!("SerialNumber")).and_then(usable),
            location: device.number(ns_string!("LocationID")),
            device,
            seen,
            descriptor,
            transport,
            watch: None,
            down: 0,
            retry: Some(Duration::ZERO),
        };
        self.entries.insert(link, entry);
        self.decide();
    }

    /// Notes that a device speaks, and what is pressed on one that Apple's framework reads.
    fn heard(&mut self, link: u64, data: &[u8]) {
        let (now, ours) = (self.now(), self.conns.contains_key(&link));
        let Some(e) = self.entries.get_mut(&link) else {
            return;
        };
        let is_pro = e.seen.model == (0x057e, 0x2009);
        let first = e.seen.heard.is_none();
        if !is_pro || data.first() == Some(&0x30) {
            e.seen.heard = Some(now);
        }
        let mut pressed = false;
        if let Some(watch) = e.watch.as_mut().filter(|_| !ours) {
            let mut out = Out::default();
            watch.report(now, data, &mut out);
            if let Some(pad) = out.pad {
                let down = pad.buttons & button::ALL;
                pressed = down & !e.down != 0 && self.focused;
                e.down = down;
            }
            if pressed && e.seen.pressed.is_none() {
                e.seen.pressed = Some(now);
            }
        }
        if first || pressed {
            self.decide();
        }
    }

    /// Who reads what, and what follows.
    fn decide(&mut self) {
        let now = self.now();
        self.looked = now;
        for (link, e) in &mut self.entries {
            if let Some(conn) = self.conns.get(link) {
                e.seen.sides = match conn.driver.kind() {
                    Kind::JoyConLeft => 1,
                    Kind::JoyConRight => 2,
                    _ => 0,
                };
            }
        }
        let mut seen: Vec<_> = self.entries.values().map(|e| e.seen.clone()).collect();
        // In the order of their sockets, so that the same sockets give the same players.
        seen.sort_by_key(|s| (self.entries[&s.link].location, s.link));
        let listed: Vec<_> = self.listed.iter().map(|(l, _)| l.clone()).collect();
        let verdict = self.arbiter.decide(now, &seen, &listed);
        self.decide_at = verdict.again.map(|again| now + again);

        for s in &seen {
            let ours = verdict.ours.contains(&s.link);
            // Listening tells who is there. Only where macOS does not have to ask the player.
            if !ours && arbiter::listen(s, &seen) {
                self.listen(s.link);
            }
            if !ours && self.conns.contains_key(&s.link) {
                self.with(s.link, |driver, out| driver.stop(out));
                self.gone(s.link);
            }
        }
        // Theirs have to go before ours come, or one controller would take two places.
        self.shakers_for(&seen, &verdict.ours);
        let mut shaken: Vec<_> = self
            .shakers
            .iter()
            .map(|(link, s)| (*link, s.device))
            .collect();
        shaken.sort_by_key(|s| s.0);
        let shaken: Vec<_> = shaken.into_iter().map(|s| s.1).collect();
        if (&verdict.unread, &shaken) != (&self.last_told.0, &self.last_told.1) {
            self.last_told = (verdict.unread.clone(), shaken.clone());
            (self.told)(Told {
                unread: verdict.unread.clone(),
                shaken,
            });
        }
        for link in verdict.ours {
            if !self.conns.contains_key(&link) {
                self.begin(link);
            }
        }
    }
    fn listen(&mut self, link: u64) {
        let Some(e) = self.entries.get_mut(&link) else {
            return;
        };
        if e.watch.is_some() || e.retry.is_none() {
            return;
        }
        if e.device.open(&self.inbox) {
            e.watch = Some(reader(e));
        } else {
            e.retry = None;
        }
    }

    /// Starts to read a HID device.
    fn begin(&mut self, link: u64) {
        let now = self.now();
        let Some(e) = self.entries.get_mut(&link) else {
            return;
        };
        if e.retry.is_none_or(|at| now < at) || self.openings.iter().any(|o| o.link == link) {
            return;
        }
        let model = e.seen.model;
        if model.0 == steam::VENDOR && held_by_steam(&e.device) {
            // Steam drives it itself while it runs.
            e.retry = Some(now + Duration::from_secs(2));
            return;
        }
        if !e.device.open(&self.inbox) {
            // A keyboard or mouse as well, and the player has not allowed that; or somebody has it to themselves.
            e.retry = None;
            return;
        }
        if model == gc_adapter::MODEL {
            // It is open, and stays so until it is unplugged.
            e.retry = None;
            e.device.out.send(Packet::Report(vec![gc_adapter::BEGIN]));
            self.adapters.insert(link, Adapter::default());
            return;
        }
        if switch2::is(model.0, model.1) {
            if e.transport == Transport::Usb {
                self.openings.push(Opening {
                    due: now,
                    tries: 20,
                    link,
                    what: What::Commands,
                });
            } else {
                e.retry = None;
            }
            return;
        }
        let driver = reader(e);
        let sure = driver.kind() != Kind::Generic;
        let (name, transport, serial) = (e.seen.name.clone(), e.transport, e.serial.clone());
        let join = if sure { Join::OnConnect } else { Join::OnPress };
        self.connect(link, driver, Way::Hid, name, transport, serial, join);
    }

    /// Motors that Apple's framework does not drive: only where it is certain whose they are.
    fn shakers_for(&mut self, seen: &[Seen], ours: &[u64]) {
        let mut keep = vec![];
        for s in seen
            .iter()
            .filter(|s| !ours.contains(&s.link) && !s.composite)
        {
            let Some(route) = Route::of(s.model.0, s.model.1) else {
                continue;
            };
            let one = seen
                .iter()
                .filter(|o| Route::of(o.model.0, o.model.1) == Some(route))
                .count()
                == 1;
            let mut same = self
                .listed
                .iter()
                .filter(|(l, _)| route.is(&l.category, &l.name, l.haptics));
            let (true, Some((_, Some(device))), None) = (one, same.next(), same.next()) else {
                continue;
            };
            let device = *device;
            let Some(e) = self.entries.get_mut(&s.link) else {
                continue;
            };
            if e.retry.is_none() || !e.device.open(&self.inbox) {
                e.retry = None;
                continue;
            }
            keep.push(s.link);
            if self
                .shakers
                .get(&s.link)
                .is_none_or(|old| old.device != device)
            {
                let mut buzz = Buzz::default();
                buzz.quiet();
                if let Some(player) = self.table.iter().position(|d| *d == Some(device)) {
                    buzz.set(self.wanted[player]);
                }
                let bluetooth = e.transport == Transport::Bluetooth;
                self.shakers.insert(
                    s.link,
                    Shaker {
                        device,
                        route,
                        bluetooth,
                        counter: 0,
                        buzz,
                    },
                );
            }
        }
        for (link, still) in self.leave_shakers(&keep) {
            if let Some(e) = self.entries.get(&link) {
                e.device.out.send(still);
            }
        }
    }
    /// Lets go of all others, and says what each of them has to be told: it may be shaking.
    fn leave_shakers(&mut self, keep: &[u64]) -> Vec<(u64, Packet)> {
        let going = self.shakers.extract_if(|link, _| !keep.contains(link));
        going.map(|(link, s)| (link, s.still())).collect()
    }
    fn shake(&mut self) {
        let now = self.now();
        for (link, s) in &mut self.shakers {
            if let (Some(motors), Some(e)) =
                (s.buzz.due(now, s.route.keep()), self.entries.get(link))
            {
                s.counter = s.counter.wrapping_add(1);
                e.device.out.send(Packet::Newest(s.route.packet(
                    s.bluetooth,
                    s.counter,
                    motors,
                )));
            }
        }
    }

    fn tick(&mut self) {
        let now = self.now();
        let due: Vec<_> = self.openings.extract_if(.., |o| o.due <= now).collect();
        for opening in due {
            self.open(opening);
        }
        if self.decide_at.is_some_and(|at| at <= now) {
            self.decide();
        }
        if now < self.ticked + TICK {
            return;
        }
        let slow = now >= self.looked + Duration::from_millis(200);
        self.ticked = now;
        let links: Vec<_> = self.conns.keys().copied().collect();
        for link in links {
            self.with(link, |driver, out| driver.tick(now, out));
        }
        self.shake();
        if slow {
            // Who has fallen silent is not told by any message.
            self.decide();
        }
    }
    fn open(&mut self, mut o: Opening) {
        let again = Duration::from_millis(100);
        match o.what {
            What::Xbox { configured } => {
                let Some(service) = Service::by_entry(o.link) else {
                    self.arbiter.learned.forget(o.link);
                    return;
                };
                let about = usb::about(&service);
                let (conn, driver): (_, Box<dyn Driver>) =
                    match usb::look(&service, configured, &self.inbox) {
                        Look::No => return self.not_yet(o, None),
                        Look::Later { configured } => return self.not_yet(o, Some(configured)),
                        Look::Gip(conn) => (conn, Box::new(Gip::new(about.vendor, about.product))),
                        Look::Xusb(conn) => (conn, Box::new(Xusb::default())),
                    };
                self.arbiter.learned.wired.insert(o.link);
                let name = about.name.unwrap_or_else(|| driver.kind().name().into());
                self.connect(
                    o.link,
                    driver,
                    Way::Usb(conn),
                    name,
                    Transport::Usb,
                    None,
                    Join::OnConnect,
                );
            }
            What::Commands => {
                let Some(e) = self.entries.get_mut(&o.link) else {
                    return;
                };
                let conn = usb_parent(&e.device)
                    .and_then(|device| usb::commands(&device, o.link, &self.inbox));
                match conn {
                    Some(conn) => {
                        let (name, serial) = (e.seen.name.clone(), e.serial.clone());
                        let driver = Box::new(Switch2::new(e.seen.model.1, Link::Usb));
                        self.connect(
                            o.link,
                            driver,
                            Way::Both(conn),
                            name,
                            Transport::Usb,
                            serial,
                            Join::OnConnect,
                        );
                    }
                    None if o.tries > 1 => {
                        (o.tries, o.due) = (o.tries - 1, self.now() + again);
                        self.openings.push(o);
                    }
                    None => e.retry = None,
                }
            }
        }
    }

    /// A wired Xbox controller could not be opened. `configured`: it has no interfaces yet, and whether we have switched it
    /// on. `None`: somebody has it. For one that was ours before that is most likely the match that is just ending.
    fn not_yet(&mut self, mut o: Opening, configured: Option<bool>) {
        let known = self.arbiter.learned.wired.contains(&o.link);
        if configured.is_none() && !known {
            return;
        }
        if let Some(configured) = configured {
            o.what = What::Xbox { configured };
        }
        o.tries -= 1;
        if o.tries > 0 {
            o.due = self.now() + Duration::from_millis(100);
            self.openings.push(o);
        } else {
            self.arbiter.learned.forget(o.link);
        }
    }

    /// Everything silent and as it was found, before the thread ends.
    fn finish(mut self) {
        let links: Vec<_> = self.conns.keys().copied().collect();
        for link in &links {
            self.with(*link, |driver, out| driver.stop(out));
        }
        for (link, s) in &self.shakers {
            if let Some(e) = self.entries.get(link) {
                e.device.out.send(s.still());
            }
        }
        // They get a moment. One that is just being unplugged gets no longer than that.
        let (done, wait) = mpsc::channel();
        let mut waiting = 0;
        let held = self.shakers.keys().chain(self.adapters.keys());
        for link in links.iter().chain(held) {
            if let Some(e) = self.entries.get(link) {
                let done = done.clone();
                e.device.out.then(move || {
                    let _ = done.send(());
                });
                waiting += 1;
            }
        }
        if let Some(radio) = &self.radio {
            radio.then(move || {
                let _ = done.send(());
            });
            waiting += 1;
        }
        let end = Instant::now() + Duration::from_millis(300);
        for _ in 0..waiting {
            if wait
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .is_err()
            {
                break;
            }
        }
        let quiet = |c: &Conn| match &c.way {
            Way::Usb(usb) | Way::Both(usb) => usb.is_quiet(),
            _ => true,
        };
        while Instant::now() < end && !self.conns.values().all(quiet) {
            std::thread::sleep(Duration::from_millis(2));
        }
        for id in self
            .conns
            .values()
            .filter_map(|c| c.device)
            .chain(self.joy_devices.values().copied())
        {
            self.hub.disconnect(id);
        }
    }
}

/// The driver for a HID device that is not a Switch 2 controller's.
fn reader(e: &Entry) -> Box<dyn Driver> {
    let (vendor, product) = e.seen.model;
    let usb = e.transport == Transport::Usb;
    if e.seen.own && vendor == ds3::VENDOR {
        Box::new(ds3::Ds3::default())
    } else if e.seen.own {
        Box::new(Steam::new(product))
    } else if vendor == 0x057e || e.descriptor.speaks_nintendo() {
        Box::new(Switch1::new(
            if vendor == 0x057e { product } else { 0 },
            usb,
        ))
    } else {
        Box::new(Hid::new(
            vendor,
            product,
            &e.seen.name,
            e.descriptor.clone(),
        ))
    }
}

/// The USB device that a HID device is an interface of.
fn usb_parent(device: &Device) -> Option<Service> {
    unsafe extern "C" {
        fn IORegistryEntryGetParentEntry(
            entry: u32,
            plane: *const std::ffi::c_char,
            parent: *mut u32,
        ) -> i32;
    }
    // SAFETY: a live device; its service belongs to it.
    let mut at = unsafe { cf::IOHIDDeviceGetService(device.object()) };
    let mut held = None;
    for _ in 0..8 {
        let mut parent = 0;
        // SAFETY: `parent` is written only on success, and is then ours.
        if unsafe { IORegistryEntryGetParentEntry(at, c"IOService".as_ptr(), &mut parent) } != 0 {
            return None;
        }
        let service = Service::new(parent)?;
        if service.is(c"IOUSBHostDevice") {
            return Some(service);
        }
        at = service.raw();
        held = Some(service);
    }
    drop(held);
    None
}
fn held_by_steam(device: &Device) -> bool {
    // SAFETY: a live device; its service belongs to it.
    let Some(id) = Some(unsafe { cf::entry(cf::IOHIDDeviceGetService(device.object())) })
        .filter(|id| *id != 0)
    else {
        return false;
    };
    let children = Service::by_entry(id)
        .map(|s| s.children())
        .unwrap_or_default();
    children
        .iter()
        .filter_map(|c| c.text(ns_string!("IOUserClientCreator")))
        .any(|who| steam::is_steam(&who))
}

/// Who played with whom, from one evening to the next. Only for a real app: a tool or a test keeps nothing.
const PARTNERS: &str = "hn.joycon.partners";
fn is_app() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}
fn partners() -> Vec<[String; 2]> {
    if !is_app() {
        return vec![];
    }
    let kept = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(PARTNERS));
    let kept = kept.map(|k| k.to_string()).unwrap_or_default();
    let pairs = kept.split(' ').filter_map(|p| p.split_once('+'));
    pairs.map(|(l, r)| [l.to_owned(), r.to_owned()]).collect()
}
fn keep_partners(all: &[[String; 2]]) {
    if is_app() {
        let text = all
            .iter()
            .map(|p| p.join("+"))
            .collect::<Vec<_>>()
            .join(" ");
        let (text, key) = (NSString::from_str(&text), NSString::from_str(PARTNERS));
        // SAFETY: a string is something the defaults can hold.
        unsafe { NSUserDefaults::standardUserDefaults().setObject_forKey(Some(&text), &key) };
    }
}

type Filter = objc2::rc::Retained<NSDictionary<NSString, AnyObject>>;
fn filter(all: &[(&NSString, i64)]) -> Filter {
    let keys: Vec<_> = all.iter().map(|(k, _)| *k).collect();
    let values: Vec<_> = all.iter().map(|(_, v)| NSNumber::new_i64(*v)).collect();
    let values: Vec<&AnyObject> = values.iter().map(|v| -> &AnyObject { v }).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// Tells of every HID device that may be a controller, those that are there already as well.
struct HidWatch {
    manager: Owned,
    inbox: Arc<Inbox>,
}
impl HidWatch {
    fn new(inbox: &Arc<Inbox>) -> Option<Self> {
        unsafe extern "C" fn found(
            inbox: *mut c_void,
            _: i32,
            _: *mut c_void,
            device: cf::CFTypeRef,
        ) {
            // SAFETY: our inbox, and a live device.
            unsafe { (*inbox.cast::<Inbox>()).post(Msg::Found(Owned::retained(device))) };
        }
        unsafe extern "C" fn lost(
            inbox: *mut c_void,
            _: i32,
            _: *mut c_void,
            device: cf::CFTypeRef,
        ) {
            // SAFETY: as above.
            unsafe {
                let link = cf::entry(cf::IOHIDDeviceGetService(device));
                (*inbox.cast::<Inbox>()).post(Msg::Lost(link));
            }
        }
        let (page, usage) = (ns_string!("DeviceUsagePage"), ns_string!("DeviceUsage"));
        let steam = [
            (ns_string!("VendorID"), i64::from(steam::VENDOR)),
            (page, i64::from(steam::PAGE)),
        ];
        // It calls itself neither a joystick nor a gamepad.
        let adapter = [
            (ns_string!("VendorID"), i64::from(gc_adapter::MODEL.0)),
            (ns_string!("ProductID"), i64::from(gc_adapter::MODEL.1)),
        ];
        let all = NSArray::from_retained_slice(&[
            filter(&[(page, 1), (usage, 4)]),
            filter(&[(page, 1), (usage, 5)]),
            filter(&steam),
            filter(&adapter),
        ]);
        // SAFETY: the inbox outlives the callbacks, which `drop` takes back on this same thread. The manager itself is not
        // opened: each device is opened for itself, so that one macOS refuses does not cost the others.
        unsafe {
            let manager = Owned::created(cf::IOHIDManagerCreate(
                std::ptr::null(),
                cf::INDEPENDENT_DEVICES,
            ))?;
            let info = Arc::as_ptr(inbox).cast_mut().cast();
            cf::IOHIDManagerSetDeviceMatchingMultiple(manager.get(), raw(&*all));
            cf::IOHIDManagerRegisterDeviceMatchingCallback(manager.get(), Some(found), info);
            cf::IOHIDManagerRegisterDeviceRemovalCallback(manager.get(), Some(lost), info);
            cf::IOHIDManagerScheduleWithRunLoop(
                manager.get(),
                cf::CFRunLoopGetCurrent(),
                cf::kCFRunLoopDefaultMode,
            );
            Some(Self {
                manager,
                inbox: inbox.clone(),
            })
        }
    }
}
impl Drop for HidWatch {
    fn drop(&mut self) {
        let info = Arc::as_ptr(&self.inbox).cast_mut().cast();
        // SAFETY: as in `new`.
        unsafe {
            cf::IOHIDManagerRegisterDeviceMatchingCallback(self.manager.get(), None, info);
            cf::IOHIDManagerRegisterDeviceRemovalCallback(self.manager.get(), None, info);
            cf::IOHIDManagerUnscheduleFromRunLoop(
                self.manager.get(),
                cf::CFRunLoopGetCurrent(),
                cf::kCFRunLoopDefaultMode,
            );
        }
    }
}

/// Tells of every USB device of the two classes that Xbox controllers have.
struct UsbWatch {
    port: *mut c_void,
    _found: Vec<Service>,
    _inbox: Arc<Inbox>,
}
impl UsbWatch {
    fn new(inbox: &Arc<Inbox>) -> Option<Self> {
        unsafe extern "C" fn matched(inbox: *mut c_void, found: u32) {
            // The iterator belongs to `UsbWatch`. Emptying it arms it for the next device.
            // SAFETY: our inbox. What the iterator returns is ours to release.
            unsafe {
                while let Some(device) = Service::new(cf::IOIteratorNext(found)) {
                    (*inbox.cast::<Inbox>()).post(Msg::UsbFound(device.entry()));
                }
            }
        }
        const FIRST: &CStr = c"IOServiceFirstMatch";
        // SAFETY: documented calls. The port and its iterators live as long as this.
        unsafe {
            let port = cf::IONotificationPortCreate(0);
            if port.is_null() {
                return None;
            }
            let source = cf::IONotificationPortGetRunLoopSource(port);
            cf::CFRunLoopAddSource(cf::CFRunLoopGetCurrent(), source, cf::kCFRunLoopDefaultMode);
            let mut this = Self {
                port,
                _found: vec![],
                _inbox: inbox.clone(),
            };
            for class in [[0xff, 0x47, 0xd0], [0xff, 0xff, 0xff]] {
                let class = filter(&[
                    (ns_string!("bDeviceClass"), class[0]),
                    (ns_string!("bDeviceSubClass"), class[1]),
                    (ns_string!("bDeviceProtocol"), class[2]),
                ]);
                let provider = NSString::from_str("IOUSBHostDevice");
                let all: Filter = NSDictionary::from_slices(
                    &[ns_string!("IOProviderClass"), ns_string!("IOPropertyMatch")],
                    &[&provider as &AnyObject, &class as &AnyObject],
                );
                let (info, mut found) = (Arc::as_ptr(inbox).cast_mut().cast(), 0);
                // The call takes one reference to the dictionary with it.
                let matching = cf::CFRetain(raw(&*all));
                if cf::IOServiceAddMatchingNotification(
                    port,
                    FIRST.as_ptr(),
                    matching,
                    matched,
                    info,
                    &mut found,
                ) == 0
                {
                    matched(info, found);
                    this._found.extend(Service::new(found));
                }
            }
            Some(this)
        }
    }
}
impl Drop for UsbWatch {
    fn drop(&mut self) {
        // SAFETY: ours, on the thread that made it. Its run loop source goes with it.
        unsafe { cf::IONotificationPortDestroy(self.port) };
    }
}

/// The machine without its devices: controllers come in as they do over Bluetooth, through drivers made for the test.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Input, proto::nintendo as n};
    use hn_abi::InputHost;

    type Log = Arc<Mutex<Vec<String>>>;
    struct Fake {
        id: &'static str,
        kind: Kind,
        /// 1 left, 2 right.
        side: u8,
        heard: bool,
        log: Log,
    }
    impl Driver for Fake {
        fn report(&mut self, _: Duration, data: &[u8], out: &mut Out) {
            self.heard = true;
            let bits = u32::from_le_bytes(data.try_into().unwrap());
            if self.side == 0 {
                out.pad = Some(RawPad {
                    buttons: bits as u16,
                    ..RawPad::default()
                });
            } else {
                out.half = Some(Half {
                    right: self.side == 2,
                    buttons: bits,
                    ..Half::default()
                });
            }
        }
        fn seat(&mut self, player: Option<usize>, _: &mut Out) {
            lock(&self.log).push(format!("{} seat {player:?}", self.id));
        }
        fn rumble(&mut self, m: Motors) {
            lock(&self.log).push(format!("{} motors {} {}", self.id, m.low, m.high));
        }
        fn kind(&self) -> Kind {
            self.kind
        }
        fn id(&self) -> Option<String> {
            Some(self.id.into())
        }
        fn heard(&self) -> bool {
            self.heard
        }
    }
    struct Room {
        input: Arc<Input>,
        machine: Machine,
        log: Log,
    }
    impl Room {
        fn new() -> Self {
            let input = Arc::new(Input::new());
            let hub = Arc::new(Hub::new(input.clone()));
            let machine = Machine::new(Inbox::new(), hub, Box::new(|_| {}));
            Self {
                input,
                machine,
                log: Log::default(),
            }
        }
        fn plug(
            &mut self,
            link: u64,
            id: &'static str,
            kind: Kind,
            side: u8,
            transport: Transport,
        ) {
            let driver = Fake {
                id,
                kind,
                side,
                heard: false,
                log: self.log.clone(),
            };
            let way = if transport == Transport::Usb {
                Way::Hid
            } else {
                Way::Air
            };
            self.machine.connect(
                link,
                Box::new(driver),
                way,
                id.into(),
                transport,
                None,
                Join::OnConnect,
            );
        }
        fn hold(&mut self, link: u64, bits: u32) {
            self.machine
                .deal(Msg::Report(link, bits.to_le_bytes().to_vec()));
        }
        fn log(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.log))
        }
        fn buttons(&self) -> [Option<u16>; PLAYERS] {
            std::array::from_fn(|p| self.input.packet(p).map(|s| s.1.buttons))
        }
    }
    const A: u32 = button::A as u32;

    #[test]
    fn a_controller_plays_once_it_speaks_and_gets_its_place_back() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.plug(2, "second002", Kind::Steam, 0, Transport::Usb);
        assert_eq!(r.buttons(), [None; 4]);
        r.hold(1, A);
        r.hold(2, 0);
        assert_eq!(r.buttons(), [Some(button::A), Some(0), None, None]);
        assert_eq!(r.log()[0], "first0001 seat Some(0)");
        r.machine.deal(Msg::Gone(1));
        assert_eq!(r.buttons(), [None, Some(0), None, None]);
        r.plug(3, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.hold(3, A);
        assert_eq!(r.buttons(), [Some(button::A), Some(0), None, None]);
    }

    #[test]
    fn motors_follow_the_player() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.plug(2, "second002", Kind::Steam, 0, Transport::Usb);
        r.hold(1, 0);
        r.hold(2, 0);
        r.log();
        r.machine.deal(Msg::Motors(1, Motors { low: 5, high: 6 }));
        assert_eq!(r.log(), ["second002 motors 5 6"]);
        r.machine.hub.swap_players(0, 1);
        r.machine.deal(Msg::Seats([None; PLAYERS])); // an old table: the hub's own counts
        let mut log = r.log();
        log.sort();
        assert_eq!(
            log,
            [
                "first0001 motors 5 6",
                "first0001 seat Some(1)",
                "second002 motors 0 0",
                "second002 seat Some(0)"
            ]
        );
    }

    #[test]
    fn a_cable_takes_over_from_bluetooth_and_not_the_other_way_round() {
        let mut r = Room::new();
        r.plug(1, "same00001", Kind::Switch2Pro, 0, Transport::Bluetooth);
        r.hold(1, 0);
        r.plug(2, "same00001", Kind::Switch2Pro, 0, Transport::Usb);
        r.hold(2, A);
        assert_eq!(r.buttons(), [Some(button::A), None, None, None]);
        assert!(!r.machine.conns.contains_key(&1));
        r.plug(3, "same00001", Kind::Switch2Pro, 0, Transport::Bluetooth);
        r.hold(3, 0);
        assert_eq!(
            (r.buttons(), r.machine.hub.devices().len()),
            ([Some(button::A), None, None, None], 1)
        );
    }

    /// After too many errors a wired Xbox controller may still be there.
    #[test]
    fn a_wired_controller_that_ends_is_looked_for_once() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::Xbox360, 0, Transport::Usb);
        r.plug(2, "silent002", Kind::Xbox360, 0, Transport::Usb);
        r.hold(1, A);
        // Each of the three reads that wait says so.
        for link in [1, 1, 1, 2, 2, 2] {
            r.machine.deal(Msg::Usb(link, None));
        }
        assert!(r.machine.conns.is_empty() && r.buttons() == [None; 4]);
        let again: Vec<_> = r.machine.openings.iter().map(|o| o.link).collect();
        assert_eq!(again, [1]);
    }

    /// On the way back from a match nobody waits a second time to learn what the lobby knew before.
    #[test]
    fn a_wired_controller_that_was_ours_is_looked_at_at_once_and_again_while_the_match_has_it() {
        let mut r = Room::new();
        r.machine.arbiter.learned.wired.insert(1);
        for link in [1, 2] {
            r.machine.deal(Msg::UsbFound(link));
        }
        let now = r.machine.now();
        let [known, new] = std::mem::take(&mut r.machine.openings)
            .try_into()
            .ok()
            .unwrap();
        assert!(known.due <= now && new.due > now + Duration::from_secs(1));
        // It is looked at for no shorter a time than a new one.
        let last = |o: &Opening| o.due + Duration::from_millis(100) * u32::from(o.tries - 1);
        assert!(last(&known) >= last(&new));
        // Somebody has both.
        r.machine.not_yet(new, None);
        assert!(r.machine.openings.is_empty());
        r.machine.not_yet(known, None);
        for _ in 2..LOOKS_AGAIN {
            let o = r.machine.openings.pop().unwrap();
            assert!((o.link, o.due > now) == (1, true));
            r.machine.not_yet(o, None);
        }
        let o = r.machine.openings.pop().unwrap();
        r.machine.not_yet(o, None);
        // Nobody gave it back: from now on it is like any other.
        assert!(r.machine.openings.is_empty() && r.machine.arbiter.learned.wired.is_empty());
    }

    #[test]
    fn what_was_learned_ends_with_the_cable() {
        let mut r = Room::new();
        for link in [1, 2] {
            r.machine.arbiter.learned.wired.insert(link);
            r.machine.arbiter.learned.late.insert(link);
        }
        r.machine.deal(Msg::Lost(1));
        r.plug(2, "first0001", Kind::Xbox360, 0, Transport::Usb);
        r.machine.deal(Msg::Usb(2, None));
        assert_eq!(r.machine.arbiter.learned, Learned::NOTHING);
    }

    #[test]
    fn two_joy_cons_are_one_player() {
        let mut r = Room::new();
        r.plug(1, "left00001", Kind::JoyConLeft, 1, Transport::Bluetooth);
        r.plug(2, "right0002", Kind::JoyConRight, 2, Transport::Bluetooth);
        r.hold(1, 0);
        r.hold(2, n::B);
        assert_eq!(r.buttons(), [Some(button::A), None, None, None]);
        let devices = r.machine.hub.devices();
        assert_eq!((devices.len(), devices[0].kind), (1, Kind::JoyCons));
        r.log();
        // Both shake, whichever half the hub thinks of.
        r.machine.deal(Msg::Motors(0, Motors { low: 1, high: 2 }));
        let mut log = r.log();
        log.sort();
        assert_eq!(log, ["left00001 motors 1 2", "right0002 motors 1 2"]);
        r.machine.deal(Msg::Gone(1));
        assert_eq!(r.buttons(), [Some(button::A), None, None, None]);
        r.machine.deal(Msg::Gone(2));
        assert_eq!((r.buttons(), r.machine.hub.devices().len()), ([None; 4], 0));
    }

    /// Our own readers report only changes at times, so what is held while another app is in front has to be asked for.
    #[test]
    fn coming_back_to_the_front_shows_what_is_held_now() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.hold(1, A);
        r.machine.hub.set_focused(false);
        r.machine.deal(Msg::Focus(false));
        assert_eq!(r.buttons()[0], Some(0));
        r.hold(1, 0);
        r.hold(1, u32::from(button::B));
        assert_eq!(r.buttons()[0], Some(0));
        r.machine.hub.set_focused(true);
        assert_eq!(r.buttons()[0], Some(0));
        r.machine.deal(Msg::Focus(true));
        assert_eq!(r.buttons()[0], Some(button::B));
    }

    /// At a match's start every controller is hung up on once, and has to be found again while others play already.
    #[test]
    fn a_player_who_is_awaited_is_listened_for() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.hold(1, 0);
        let one = Need {
            playing: true,
            ..Need::default()
        };
        assert_eq!(r.machine.needed(), one);
        r.machine.deal(Msg::Awaited(true));
        let awaited = Need {
            awaited: true,
            ..one
        };
        assert_eq!(r.machine.needed(), awaited);
        r.machine.deal(Msg::Awaited(false));
        assert_eq!(r.machine.needed(), one);
    }

    /// In the lobby a friend may join as long as there is a place. A match is left alone, also while its menu is open.
    #[test]
    fn a_friend_is_listened_for_while_there_is_a_place() {
        let mut r = Room::new();
        for (link, id) in [
            (1, "first0001"),
            (2, "second002"),
            (3, "third0003"),
            (4, "fourth004"),
        ] {
            assert!(r.machine.has_room());
            r.plug(link, id, Kind::DualShock3, 0, Transport::Usb);
            r.hold(link, 0);
        }
        assert!(!r.machine.has_room());
        r.machine.deal(Msg::Gone(4));
        assert!(r.machine.has_room());
        r.machine.deal(Msg::Match(true));
        r.machine.deal(Msg::Match(false));
        assert!(!r.machine.has_room());
    }

    /// A Pro Controller that falls silent would keep its place and what it held last.
    #[test]
    fn who_fell_silent_is_noticed_while_another_one_plays() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        let mut looks = 0;
        for _ in 0..67 {
            // The clock goes on by a report's 15 ms.
            r.machine.began -= Duration::from_millis(15);
            r.hold(1, A);
            let before = r.machine.looked;
            r.machine.tick();
            looks += usize::from(r.machine.looked != before);
        }
        assert!((3..=5).contains(&looks), "{looks} in a second");
    }

    /// With two of a make nobody knows whose motors are whose, so neither is shaken.
    #[test]
    fn one_that_is_no_longer_shaken_is_told_to_be_still() {
        let mut r = Room::new();
        r.plug(1, "first0001", Kind::DualShock3, 0, Transport::Usb);
        r.hold(1, 0);
        let device = r.machine.device_of(1).unwrap();
        for link in [7, 8] {
            let shaker = Shaker {
                device,
                route: Route::Stadia,
                bluetooth: true,
                counter: 0,
                buzz: Buzz::default(),
            };
            r.machine.shakers.insert(link, shaker);
        }
        let still = Packet::Report(vec![5, 0, 0, 0, 0]);
        assert_eq!(r.machine.leave_shakers(&[8]), [(7, still)]);
        assert!(r.machine.leave_shakers(&[8]).is_empty() && r.machine.shakers.len() == 1);
    }

    #[test]
    fn a_filler_is_no_serial_number() {
        for none in ["", "1234567", "000000000000", "00:00:00:00:00:00"] {
            assert_eq!(usable(none.into()), None, "{none}");
        }
        assert_eq!(usable("98:B6:E9:00:00:01".into()).unwrap(), "98b6e9000001");
    }

    /// Two controllers in Nintendo's adapter are two players, and one that is pulled out leaves alone.
    #[test]
    fn every_socket_of_a_gamecube_adapter_is_a_controller() {
        let mut room = Room::new();
        room.machine.adapters.insert(9, Adapter::default());
        let rest = [0x14, 0, 0, 128, 128, 128, 128, 30, 30];
        let report = |shares: [[u8; 9]; 4]| {
            let mut all = vec![0x21];
            all.extend(shares.concat());
            all
        };
        let kinds = |room: &Room| -> Vec<_> {
            let all = room.machine.hub.devices();
            all.iter().map(|d| (d.kind, d.player)).collect()
        };
        let mut second = rest;
        second[1] = 0x02;
        let both = report([rest, [0; 9], second, [0; 9]]);
        room.machine.deal(Msg::Report(9, both));
        let kind = Kind::GameCube;
        assert_eq!(kinds(&room), [(kind, Some(0)), (kind, Some(1))]);
        assert_eq!(room.input.pad(1).unwrap().buttons, button::A);
        assert_eq!(room.input.pad(0).unwrap().buttons, 0);
        let one = report([[0; 9], [0; 9], rest, [0; 9]]);
        room.machine.deal(Msg::Report(9, one));
        assert_eq!(kinds(&room), [(kind, Some(1))]);
        // And with the adapter all of them.
        room.machine.deal(Msg::Lost(9));
        assert!(kinds(&room).is_empty() && room.machine.conns.is_empty());
    }
}
