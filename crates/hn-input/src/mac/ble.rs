//! Bluetooth for Switch 2 controllers, which macOS does not pair itself: finds them, connects them, and moves bytes.
//!
//! macOS ends a program that touches Bluetooth without a sentence for the player in its Info.plist
//! (`NSBluetoothAlwaysUsageDescription`), so without one nothing here starts. It asks the player the first time, so it
//! starts by itself only when they have said yes before, and otherwise on the page that says so.
//!
//! A controller that calls this Mac is answered whenever we listen. One whose round button is held may be meant for a
//! console next door: it is only noted, and only while the guide is open ([`callers`]). It is taken when
//! [`finding`](crate::finding) says so ([`Radio::allow`]).
//!
//! All of CoreBluetooth's objects stay on one queue. Everybody else sends to it.
use super::{
    cf::arc4random_buf,
    runner::{Inbox, Msg, fast_queue, new_link},
};
use crate::{
    Kind,
    finding::{Caller, Spot},
    pairing::Bluetooth,
    proto::{
        Send as Packet,
        switch2::{
            ANSWERS, Advert, COMMANDS, CONSOLE_COMMANDS, INPUT, Link, RUMBLES, SIDE_INPUTS,
            Switch2, Welcome, welcome,
        },
    },
};
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::{
    AnyThread, ClassType, DefinedClass, define_class, extern_class, msg_send,
    rc::{Allocated, Retained, Weak as WeakObject, autoreleasepool},
    runtime::{AnyObject, NSObject},
};
use objc2_foundation::{
    NSArray, NSBundle, NSData, NSDictionary, NSError, NSNumber, NSString, ns_string,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU8, Ordering::*},
    },
    time::{Duration, Instant},
};

#[link(name = "CoreBluetooth", kind = "framework")]
unsafe extern "C" {
    static CBAdvertisementDataManufacturerDataKey: &'static NSString;
    static CBCentralManagerScanOptionAllowDuplicatesKey: &'static NSString;
}
#[link(name = "IOBluetooth", kind = "framework")]
unsafe extern "C" {}

macro_rules! classes {
    ($($name:ident),*) => {$(
        extern_class!(
            #[unsafe(super(NSObject))]
            #[derive(PartialEq)]
            struct $name;
        );
    )*};
}
classes!(
    CBCentralManager,
    CBPeripheral,
    CBService,
    CBCharacteristic,
    CBUUID,
    NSUUID,
    IOBluetoothHostController
);

/// Without an answer from the player it is `Unknown`, and nothing has been asked.
pub fn state() -> Bluetooth {
    match STATE.load(Acquire) {
        1 => Bluetooth::Asking,
        2 => Bluetooth::On,
        3 => Bluetooth::Off,
        4 => Bluetooth::Denied,
        _ if !may_ask() => Bluetooth::NotPossible,
        _ => match authorization() {
            1 | 2 => Bluetooth::Denied,
            _ => Bluetooth::Unknown,
        },
    }
}
static STATE: AtomicU8 = AtomicU8::new(0);

fn may_ask() -> bool {
    let key = ns_string!("NSBluetoothAlwaysUsageDescription");
    NSBundle::mainBundle()
        .objectForInfoDictionaryKey(key)
        .is_some()
}
fn authorization() -> isize {
    // SAFETY: a class property that never asks.
    unsafe { msg_send![CBCentralManager::class(), authorization] }
}
/// The player has said yes, now or on another day.
pub fn is_allowed() -> bool {
    may_ask() && authorization() == 3
}

/// Those whose round button is held, and when each was heard last.
static CALLING: Mutex<Vec<(Caller, Instant)>> = Mutex::new(Vec::new());
/// They call many times a second.
const STILL_CALLING: Duration = Duration::from_millis(2500);
fn calling() -> MutexGuard<'static, Vec<(Caller, Instant)>> {
    CALLING.lock().unwrap_or_else(PoisonError::into_inner)
}
/// Two that call in turn keep their places, as the page has a button for each.
fn note(all: &mut Vec<(Caller, Instant)>, caller: Caller, now: Instant) {
    match all.iter_mut().find(|(c, _)| c.spot == caller.spot) {
        Some(old) => *old = (caller, now),
        None => all.push((caller, now)),
    }
}
/// New Switch 2 controllers that want to be paired now.
pub fn callers() -> Vec<Caller> {
    let mut all = calling();
    all.retain(|(_, at)| at.elapsed() < STILL_CALLING);
    all.iter().map(|(c, _)| c.clone()).collect()
}
/// Always the same number for the same controller, as long as macOS has the same name for it. Never a Bluetooth address.
fn spot(key: &str) -> Spot {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    Spot::new(hasher.finish() | 1 << 63)
}
/// Whether to answer a controller that is calling now.
fn answers(welcome: Welcome, guide_open: bool, allowed: bool) -> bool {
    match welcome {
        Welcome::No => false,
        Welcome::Back => true,
        Welcome::Pair | Welcome::Guest => guide_open && allowed,
    }
}

/// How much to listen. Listening takes air time from the controllers that play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Need {
    pub guide_open: bool,
    pub in_match: bool,
    /// Somebody has a controller.
    pub playing: bool,
    /// In the menus, and somebody could still join.
    pub room: bool,
    /// Somebody's controller is not there.
    pub awaited: bool,
    /// One dropped off a moment ago, or is awaited since a moment ago.
    pub missing: bool,
}
/// How long everything is done to get one back. After that the players who are there get most of the air time.
const MOMENT: Duration = Duration::from_secs(60);
/// For somebody who is awaited, and for a friend who may join in the menus: heard within two seconds.
const FOR_SOMEBODY: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
const PULSE: Duration = Duration::from_millis(400);
const EVERY: Duration = Duration::from_secs(12);
/// Whether to listen now, and when to look again. `at`: time since the listening in turns began.
fn listen(need: Need, at: Duration) -> (bool, Duration) {
    let look = Duration::from_millis(1500);
    if need.guide_open || need.missing || !need.playing && !need.in_match {
        return (true, look);
    }
    let [pulse, every] = match need {
        Need { awaited: true, .. } => FOR_SOMEBODY,
        Need { in_match: true, .. } => return (false, look),
        Need { room: true, .. } => FOR_SOMEBODY,
        // Everyone is there: a thirtieth of the time is enough.
        _ => [PULSE, EVERY],
    };
    let turn = Duration::from_nanos((at.as_nanos() % every.as_nanos()) as u64);
    if turn < pulse {
        (true, pulse - turn)
    } else {
        (false, every - turn)
    }
}

/// A connection to one controller.
struct Session {
    link: u64,
    peripheral: Retained<CBPeripheral>,
    product: u16,
    welcome: Welcome,
    ways: HashMap<String, Retained<CBCharacteristic>>,
    began: bool,
    since: Instant,
    /// Since when the radio takes no more rumble.
    full: Option<Instant>,
}
#[derive(Default)]
struct Air {
    manager: Option<Retained<CBCentralManager>>,
    sessions: Vec<Session>,
    /// This Mac, lowest byte first.
    this_mac: Option<[u8; 6]>,
    asked_address: bool,
    /// Have played here since the app started, by the name Bluetooth has for them.
    known: HashSet<String>,
    tried: HashMap<String, Instant>,
    /// The new one that may be paired.
    allowed: Option<Spot>,
    need: Need,
    lost: Option<Instant>,
    /// Since when somebody is awaited.
    awaited: Option<Instant>,
    turns: Option<Instant>,
    scanning: bool,
}
impl Air {
    /// True when it is another one.
    fn set_need(&mut self, need: Need) -> bool {
        self.awaited = need
            .awaited
            .then(|| self.awaited.unwrap_or_else(Instant::now));
        std::mem::replace(&mut self.need, need) != need
    }
    fn need(&self) -> Need {
        let lately = |since: Option<Instant>| since.is_some_and(|at| at.elapsed() < MOMENT);
        Need {
            missing: lately(self.lost) || lately(self.awaited),
            ..self.need
        }
    }
}
struct Ivars {
    air: RefCell<Air>,
    inbox: Arc<Inbox>,
    queue: DispatchRetained<DispatchQueue>,
}

define_class!(
    // SAFETY: NSObject has no conditions for its subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "HnInputAir"]
    #[ivars = Ivars]
    struct Delegate;

    // The methods of CBCentralManagerDelegate and CBPeripheralDelegate that are wanted, with the headers' signatures.
    impl Delegate {
        #[unsafe(method(centralManagerDidUpdateState:))]
        fn state(&self, manager: &CBCentralManager) {
            self.changed(manager);
        }
        #[unsafe(method(centralManager:didDiscoverPeripheral:advertisementData:RSSI:))]
        fn found(&self, manager: &CBCentralManager, p: &CBPeripheral, data: &NSDictionary<NSString, AnyObject>, _rssi: &NSNumber) {
            self.discovered(manager, p, data);
        }
        #[unsafe(method(centralManager:didConnectPeripheral:))]
        fn connected(&self, _manager: &CBCentralManager, p: &CBPeripheral) {
            // SAFETY: the header's signatures.
            unsafe {
                let _: () = msg_send![p, setDelegate: self];
                let _: () = msg_send![p, discoverServices: None::<&NSArray<CBUUID>>];
            }
        }
        #[unsafe(method(centralManager:didFailToConnectPeripheral:error:))]
        fn failed(&self, _manager: &CBCentralManager, p: &CBPeripheral, _error: Option<&NSError>) {
            self.ended(p);
        }
        #[unsafe(method(centralManager:didDisconnectPeripheral:error:))]
        fn disconnected(&self, _manager: &CBCentralManager, p: &CBPeripheral, _error: Option<&NSError>) {
            self.ended(p);
        }
        #[unsafe(method(peripheral:didDiscoverServices:))]
        fn services(&self, p: &CBPeripheral, _error: Option<&NSError>) {
            // SAFETY: the header's signatures.
            unsafe {
                let services: Option<Retained<NSArray<CBService>>> = msg_send![p, services];
                for service in services.iter().flatten() {
                    let _: () = msg_send![p, discoverCharacteristics: None::<&NSArray<CBUUID>>, forService: &*service];
                }
            }
        }
        #[unsafe(method(peripheral:didDiscoverCharacteristicsForService:error:))]
        fn ways(&self, p: &CBPeripheral, service: &CBService, _error: Option<&NSError>) {
            self.learn(p, service);
        }
        #[unsafe(method(peripheral:didUpdateNotificationStateForCharacteristic:error:))]
        fn listening(&self, p: &CBPeripheral, way: &CBCharacteristic, error: Option<&NSError>) {
            if error.is_some() {
                self.drop_it(p);
            } else if name_of(way) == ANSWERS {
                self.begin(p);
            }
        }
        #[unsafe(method(peripheral:didUpdateValueForCharacteristic:error:))]
        fn value(&self, p: &CBPeripheral, way: &CBCharacteristic, error: Option<&NSError>) {
            // SAFETY: the header's signature.
            let value: Option<Retained<NSData>> = unsafe { msg_send![way, value] };
            let (Some(value), None) = (value, error) else { return };
            let ivars = self.ivars();
            let Some(link) = ivars.air.borrow().sessions.iter().find(|s| *s.peripheral == *p).map(|s| s.link) else {
                return;
            };
            let data = value.to_vec();
            ivars.inbox.post(if name_of(way) == ANSWERS { Msg::Answer(link, data) } else { Msg::Report(link, data) });
        }
        #[unsafe(method(peripheral:didModifyServices:))]
        fn modified(&self, p: &CBPeripheral, _gone: &NSArray<CBService>) {
            self.drop_it(p);
        }
    }
);
// SAFETY: made on one thread, and from then on used on its queue only, except for `ivars.queue` and `ivars.inbox`, which
// may be used from everywhere.
unsafe impl Send for Delegate {}
unsafe impl Sync for Delegate {}

fn name_of(way: &CBCharacteristic) -> String {
    // SAFETY: the headers' signatures.
    unsafe {
        let id: Retained<CBUUID> = msg_send![way, UUID];
        let text: Retained<NSString> = msg_send![&id, UUIDString];
        text.to_string()
    }
}
fn key_of(p: &CBPeripheral) -> String {
    // SAFETY: the headers' signatures.
    unsafe {
        let id: Retained<NSUUID> = msg_send![p, identifier];
        let text: Retained<NSString> = msg_send![&id, UUIDString];
        text.to_string()
    }
}
fn yes(key: &NSString) -> Retained<NSDictionary<NSString, NSNumber>> {
    NSDictionary::from_slices(&[key], &[&*NSNumber::new_bool(true)])
}
/// "aa-bb-cc-dd-ee-ff", highest byte first, as macOS writes it.
fn address(text: &str) -> Option<[u8; 6]> {
    let mut bytes = [0; 6];
    let mut parts = text.split(['-', ':']);
    for byte in bytes.iter_mut().rev() {
        *byte = u8::from_str_radix(parts.next()?, 16).ok()?;
    }
    (parts.next().is_none() && bytes != [0; 6]).then_some(bytes)
}

impl Delegate {
    fn new(inbox: Arc<Inbox>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars {
            air: RefCell::default(),
            inbox,
            queue: fast_queue("hn-input.bluetooth"),
        });
        // SAFETY: NSObject's own initialiser.
        unsafe { msg_send![super(this), init] }
    }
    /// Does something on the queue, unless we are gone by then.
    fn on_queue(this: &Retained<Self>, f: impl FnOnce(&Self) + Send + 'static) {
        let weak = Carry(WeakObject::from_retained(this));
        this.ivars().queue.exec_async(move || {
            let weak = weak;
            autoreleasepool(|_| {
                if let Some(this) = weak.0.load() {
                    f(&this);
                }
            });
        });
    }

    fn turn_on(&self) {
        if self.ivars().air.borrow().manager.is_some() || !may_ask() {
            return;
        }
        STATE.store(if is_allowed() { 0 } else { 1 }, Release);
        // SAFETY: the header's signature. The manager does not keep its delegate; `Bluetooth`'s owner does.
        let manager: Retained<CBCentralManager> = unsafe {
            let this: Allocated<CBCentralManager> = msg_send![CBCentralManager::class(), alloc];
            msg_send![this, initWithDelegate: self, queue: &*self.ivars().queue]
        };
        self.ivars().air.borrow_mut().manager = Some(manager);
    }
    fn changed(&self, manager: &CBCentralManager) {
        // SAFETY: the header's signature.
        let state: isize = unsafe { msg_send![manager, state] };
        let now = match state {
            3 => 4,                   // not allowed
            4 => 3,                   // off
            5 => 2,                   // on
            _ => STATE.load(Acquire), // starting again, or not known yet
        };
        STATE.store(now, Release);
        if state == 5 {
            let first = !std::mem::replace(&mut self.ivars().air.borrow_mut().asked_address, true);
            if first {
                self.learn_address();
            }
            self.scan();
            return;
        }
        // Off: macOS forgets every connection without a word about any of them.
        let sessions = {
            let mut air = self.ivars().air.borrow_mut();
            (air.scanning, air.lost) = (false, None);
            air.tried.clear();
            std::mem::take(&mut air.sessions)
        };
        for s in sessions {
            self.ivars().inbox.post(Msg::Gone(s.link));
        }
    }
    /// This Mac's own address, which a paired controller calls for.
    fn learn_address(&self) {
        // SAFETY: the headers' signatures. Asked only after the player has allowed Bluetooth.
        let text: Option<Retained<NSString>> = unsafe {
            let host: Option<Retained<IOBluetoothHostController>> =
                msg_send![IOBluetoothHostController::class(), defaultController];
            host.and_then(|host| msg_send![&host, addressAsString])
        };
        self.ivars().air.borrow_mut().this_mac = text.and_then(|t| address(&t.to_string()));
    }

    /// Starts or stops listening. Returns when to look again.
    fn scan(&self) -> Duration {
        let mut air = self.ivars().air.borrow_mut();
        let Some(manager) = air.manager.clone().filter(|_| STATE.load(Acquire) == 2) else {
            return Duration::from_millis(1500);
        };
        let turns = air.turns.get_or_insert_with(Instant::now).elapsed();
        let (on, next) = listen(air.need(), turns);
        if on == air.scanning {
            return next;
        }
        air.scanning = on;
        drop(air);
        // SAFETY: the header's signatures. A controller calls for a moment only, so every call counts.
        unsafe {
            if on {
                let options = yes(CBCentralManagerScanOptionAllowDuplicatesKey);
                let _: () = msg_send![&manager, scanForPeripheralsWithServices: None::<&NSArray<CBUUID>>, options: &*options];
            } else {
                let _: () = msg_send![&manager, stopScan];
            }
        }
        next
    }

    fn discovered(
        &self,
        manager: &CBCentralManager,
        p: &CBPeripheral,
        data: &NSDictionary<NSString, AnyObject>,
    ) {
        // SAFETY: the framework's own constant.
        let maker = data.objectForKey(unsafe { CBAdvertisementDataManufacturerDataKey });
        let maker = maker.as_ref().and_then(|m| m.downcast_ref::<NSData>());
        // Everybody's headphones and watches end here.
        let Some(advert) = maker.and_then(|m| Advert::parse(&m.to_vec())) else {
            return;
        };
        let key = key_of(p);
        let mut air = self.ivars().air.borrow_mut();
        let known = air.known.contains(&key);
        let welcome = welcome(&advert, air.this_mac, known);
        let lately = air
            .tried
            .get(&key)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        let here = air.sessions.iter().any(|s| *s.peripheral == *p);
        let new = matches!(welcome, Welcome::Pair | Welcome::Guest);
        let (spot, open) = (spot(&key), air.need.guide_open);
        if new && open && !here {
            let kind = Kind::from_device(0x057e, advert.product, "", true);
            let known = false;
            note(&mut calling(), Caller { spot, kind, known }, Instant::now());
        }
        if here || lately || !answers(welcome, open, air.allowed == Some(spot)) {
            return;
        }
        if new {
            air.allowed = None;
        }
        air.tried.insert(key, Instant::now());
        air.sessions.push(Session {
            link: new_link(),
            // SAFETY: a live object.
            peripheral: unsafe { Retained::retain(std::ptr::from_ref(p).cast_mut()) }
                .expect("not null"),
            product: advert.product,
            welcome,
            ways: HashMap::new(),
            began: false,
            since: Instant::now(),
            full: None,
        });
        drop(air);
        // Twice as many reports as macOS asks for by itself.
        let options = yes(ns_string!("kCBConnectOptionRequiresLowLatency"));
        // SAFETY: the header's signature.
        let _: () = unsafe { msg_send![manager, connectPeripheral: p, options: &*options] };
    }
    fn learn(&self, p: &CBPeripheral, service: &CBService) {
        // SAFETY: the header's signature.
        let all: Option<Retained<NSArray<CBCharacteristic>>> =
            unsafe { msg_send![service, characteristics] };
        let mut air = self.ivars().air.borrow_mut();
        let Some(s) = air.sessions.iter_mut().find(|s| *s.peripheral == *p) else {
            return;
        };
        let had = s.ways.len();
        s.ways
            .extend(all.iter().flatten().map(|way| (name_of(&way), way)));
        let ready = [INPUT, COMMANDS, ANSWERS]
            .iter()
            .all(|w| s.ways.contains_key(*w));
        let way = s
            .ways
            .get(ANSWERS)
            .cloned()
            .filter(|_| ready && !s.began && s.ways.len() > had);
        drop(air);
        if let Some(way) = way {
            notify(p, &way);
        }
    }
    /// It listens for commands: over to its driver.
    fn begin(&self, p: &CBPeripheral) {
        let mut air = self.ivars().air.borrow_mut();
        let this_mac = air.this_mac;
        let Some(s) = air
            .sessions
            .iter_mut()
            .find(|s| *s.peripheral == *p && !s.began)
        else {
            return;
        };
        s.began = true;
        let mut keys = [[0_u8; 16]; 2];
        // SAFETY: as many bytes as there are.
        unsafe { arc4random_buf(keys.as_mut_ptr().cast(), 32) };
        let console = CONSOLE_COMMANDS.iter().any(|w| s.ways.contains_key(*w));
        let link = Link::Bluetooth {
            welcome: s.welcome,
            this_mac: this_mac.unwrap_or_default(),
            keys,
            console,
        };
        let msg = Msg::Air(s.link, Box::new(Switch2::new(s.product, link)));
        drop(air);
        self.ivars().inbox.post(msg);
    }
    fn ended(&self, p: &CBPeripheral) {
        let mut air = self.ivars().air.borrow_mut();
        let Some(at) = air.sessions.iter().position(|s| *s.peripheral == *p) else {
            return;
        };
        let session = air.sessions.remove(at);
        air.lost = Some(Instant::now());
        drop(air);
        self.ivars().inbox.post(Msg::Gone(session.link));
        self.scan();
    }
    fn drop_it(&self, p: &CBPeripheral) {
        let manager = self.ivars().air.borrow().manager.clone();
        if let Some(manager) = manager {
            // SAFETY: the header's signature.
            let _: () = unsafe { msg_send![&manager, cancelPeripheralConnection: p] };
        }
        // Without waiting for macOS's word, which does not come for one that never was connected.
        self.ended(p);
    }

    fn send(&self, link: u64, packet: Packet) {
        let mut air = self.ivars().air.borrow_mut();
        let Some(s) = air.sessions.iter_mut().find(|s| s.link == link) else {
            return;
        };
        let find = |s: &Session, names: &[&str]| names.iter().find_map(|n| s.ways.get(*n)).cloned();
        let (way, data) = match packet {
            Packet::Command {
                bytes,
                console: false,
            } => (find(s, &[COMMANDS]), bytes),
            Packet::Command {
                bytes,
                console: true,
            } => (find(s, &CONSOLE_COMMANDS), bytes),
            Packet::Report(bytes) => (find(s, &RUMBLES), bytes),
            Packet::Newest(bytes) => {
                // SAFETY: the header's signature.
                let ready: bool = unsafe { msg_send![&s.peripheral, canSendWriteWithoutResponse] };
                // One that would wait is late by the time it is played. But macOS's "no" can last until something is sent.
                let full = *s.full.get_or_insert_with(Instant::now);
                if !ready && full.elapsed() < Duration::from_millis(250) {
                    return;
                }
                s.full = None;
                (find(s, &RUMBLES), bytes)
            }
            Packet::Listen { side } => {
                let names: &[&str] = if side { &SIDE_INPUTS } else { &[INPUT] };
                let (p, way) = (s.peripheral.clone(), find(s, names));
                let key = key_of(&p);
                air.known.insert(key);
                drop(air);
                if let Some(way) = way {
                    notify(&p, &way);
                }
                return;
            }
            Packet::Feature(_) | Packet::Get { .. } => return,
        };
        let p = s.peripheral.clone();
        drop(air);
        if let Some(way) = way {
            // SAFETY: the header's signature. 1: without an answer.
            let _: () = unsafe {
                msg_send![&p, writeValue: &*NSData::with_bytes(&data), forCharacteristic: &*way, type: 1_isize]
            };
        }
    }
    /// Ends what has been connecting for ten seconds.
    fn tidy(&self) {
        let late: Vec<_> = {
            let air = self.ivars().air.borrow();
            let late = air
                .sessions
                .iter()
                .filter(|s| !s.began && s.since.elapsed() > Duration::from_secs(10));
            late.map(|s| s.peripheral.clone()).collect()
        };
        for p in late {
            self.drop_it(&p);
        }
    }
}
fn notify(p: &CBPeripheral, way: &CBCharacteristic) {
    // SAFETY: the header's signature.
    let _: () = unsafe { msg_send![p, setNotifyValue: true, forCharacteristic: way] };
}
struct Carry(WeakObject<Delegate>);
// SAFETY: the delegate itself may be sent, see above.
unsafe impl Send for Carry {}

/// The runner's end of it.
pub struct Radio {
    delegate: Retained<Delegate>,
}
impl Radio {
    pub fn new(inbox: Arc<Inbox>) -> Self {
        let this = Self {
            delegate: Delegate::new(inbox),
        };
        if is_allowed() {
            this.turn_on();
        }
        this
    }
    /// Asks the player if they have not been asked.
    pub fn turn_on(&self) {
        let this = &self.delegate;
        Delegate::on_queue(this, Delegate::turn_on);
        fn again(this: &Delegate) {
            this.tidy();
            let next = this.scan().max(Duration::from_millis(20));
            // SAFETY: a live object of ours.
            let this =
                unsafe { Retained::retain(std::ptr::from_ref(this).cast_mut()) }.expect("not null");
            let queue = this.ivars().queue.clone();
            let weak = Carry(WeakObject::from_retained(&this));
            drop(this);
            let when = DispatchTime::NOW.time(next.as_nanos() as i64);
            let _ = queue.after(when, move || {
                let weak = weak;
                if let Some(this) = weak.0.load() {
                    again(&this);
                }
            });
        }
        Delegate::on_queue(this, |this| {
            // Once: the first time there is a manager.
            if this.ivars().air.borrow().turns.is_none()
                && this.ivars().air.borrow().manager.is_some()
            {
                this.ivars().air.borrow_mut().turns = Some(Instant::now());
                again(this);
            }
        });
    }
    pub fn need(&self, need: Need) {
        Delegate::on_queue(&self.delegate, move |this| {
            let changed = {
                let mut air = this.ivars().air.borrow_mut();
                if !need.guide_open {
                    air.allowed = None;
                    calling().clear();
                }
                air.set_need(need)
            };
            if changed {
                this.scan();
            }
        });
    }
    /// This new one may be paired, at its next call. `None`: nobody.
    pub fn allow(&self, spot: Option<Spot>) {
        Delegate::on_queue(&self.delegate, move |this| {
            this.ivars().air.borrow_mut().allowed = spot;
        });
    }
    pub fn send(&self, link: u64, packet: Packet) {
        Delegate::on_queue(&self.delegate, move |this| this.send(link, packet));
    }
    /// Hangs up.
    pub fn drop_link(&self, link: u64) {
        Delegate::on_queue(&self.delegate, move |this| {
            let p = this
                .ivars()
                .air
                .borrow()
                .sessions
                .iter()
                .find(|s| s.link == link)
                .map(|s| s.peripheral.clone());
            if let Some(p) = p {
                this.drop_it(&p);
            }
        });
    }
    /// Calls `f` once everything sent before is out.
    pub fn then(&self, f: impl FnOnce() + Send + 'static) {
        self.delegate.ivars().queue.exec_async(f);
    }
}
impl Drop for Radio {
    fn drop(&mut self) {
        // On the queue, and before this returns: afterwards nobody calls the delegate, which may go.
        let this = Carry(WeakObject::from_retained(&self.delegate));
        self.delegate.ivars().queue.exec_sync(move || {
            let this = this;
            let Some(this) = this.0.load() else { return };
            let mut air = this.ivars().air.borrow_mut();
            let sessions = std::mem::take(&mut air.sessions);
            let Some(manager) = air.manager.take() else {
                return;
            };
            drop(air);
            // SAFETY: the headers' signatures.
            unsafe {
                for s in &sessions {
                    let _: () = msg_send![&s.peripheral, setDelegate: None::<&NSObject>];
                    let _: () = msg_send![&manager, cancelPeripheralConnection: &*s.peripheral];
                }
                let _: () = msg_send![&manager, setDelegate: None::<&NSObject>];
                if STATE.load(Acquire) == 2 {
                    let _: () = msg_send![&manager, stopScan];
                }
            }
            STATE.store(0, Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::{runtime::AnyClass, sel};

    #[test]
    fn a_test_may_not_use_bluetooth_and_does_not_try() {
        // This program has no Info.plist, so macOS would end it.
        assert!(!is_allowed());
        assert_eq!(state(), Bluetooth::NotPossible);
        let radio = Radio::new(Inbox::new());
        radio.turn_on();
        radio.need(Need {
            guide_open: true,
            ..Need::default()
        });
        radio.send(1, Packet::Report(vec![1]));
        radio.drop_link(1);
        drop(radio);
        assert_eq!(state(), Bluetooth::NotPossible);
    }

    /// Somebody next door holds the round button to pair theirs with a console.
    #[test]
    fn a_new_controller_is_taken_only_on_the_page_and_only_when_chosen() {
        for new in [Welcome::Pair, Welcome::Guest] {
            assert!(!answers(new, false, false) && !answers(new, false, true));
            assert!(!answers(new, true, false) && answers(new, true, true));
        }
        // One of ours wakes this Mac at any time. One that calls a console never does.
        assert!(answers(Welcome::Back, false, false));
        assert!(!answers(Welcome::No, true, true));
        assert_ne!(spot("A"), spot("B"));
        assert_eq!(spot("A"), spot("A"));
    }

    #[test]
    fn two_that_call_in_turn_keep_their_places() {
        let mut all = vec![];
        for name in ["A", "B", "A", "B", "B", "A"] {
            let (spot, kind) = (spot(name), Kind::Switch2Pro);
            let known = false;
            note(&mut all, Caller { spot, kind, known }, Instant::now());
            let spots: Vec<_> = all.iter().map(|(c, _)| c.spot).collect();
            assert_eq!(spots[0], super::spot("A"));
            assert!(spots.len() == 1 || spots[1..] == [super::spot("B")]);
        }
    }

    #[test]
    fn listening_leaves_the_air_to_the_players() {
        let ms = Duration::from_millis;
        let menus = Need {
            playing: true,
            ..Need::default()
        };
        assert!(listen(Need::default(), ms(5000)).0);
        assert_eq!(listen(menus, ms(100)), (true, ms(300)));
        assert_eq!(listen(menus, ms(12_400)), (false, ms(11_600)));
        assert!(
            listen(
                Need {
                    guide_open: true,
                    ..menus
                },
                ms(5000)
            )
            .0
        );
        let game = Need {
            in_match: true,
            ..menus
        };
        assert!(!listen(game, ms(100)).0);
        // Somebody's battery died: they are waited for.
        assert!(
            listen(
                Need {
                    missing: true,
                    ..game
                },
                ms(5000)
            )
            .0
        );
    }

    /// A match begins as a program of its own, which has lost nobody yet.
    #[test]
    fn somebody_who_is_awaited_is_heard_whenever_they_press() {
        let ms = Duration::from_millis;
        let heard = |air: &Air| {
            let looks = (0..12_000).step_by(100);
            looks.filter(|at| listen(air.need(), ms(*at)).0).count()
        };
        let mut air = Air::default();
        let playing = Need {
            playing: true,
            ..Need::default()
        };
        assert!(air.set_need(playing));
        assert_eq!(heard(&air), 4, "of 120");
        // With a place free a friend's is heard within two seconds, but not while a match is on.
        let room = Need {
            room: true,
            ..playing
        };
        air.set_need(room);
        assert_eq!(heard(&air), 40);
        assert_eq!(listen(air.need(), ms(1000)), (false, ms(2000)));
        air.set_need(Need {
            in_match: true,
            ..room
        });
        assert_eq!(heard(&air), 0);
        let awaited = Need {
            awaited: true,
            ..playing
        };
        assert!(air.set_need(awaited) && !air.set_need(awaited));
        assert_eq!(heard(&air), 120);
        // Whoever went on without them plays with less in the way, and they still are found within three seconds.
        air.awaited = Instant::now().checked_sub(MOMENT);
        air.set_need(Need {
            in_match: true,
            ..awaited
        });
        assert_eq!(heard(&air), 40);
        assert_eq!(listen(air.need(), ms(3100)), (true, ms(900)));
        assert_eq!(listen(air.need(), ms(5000)), (false, ms(1000)));
        air.set_need(playing);
        assert_eq!(heard(&air), 4);
    }

    #[test]
    fn this_macs_address() {
        assert_eq!(address("01-02-03-04-05-06"), Some([6, 5, 4, 3, 2, 1]));
        assert_eq!(address("00-00-00-00-00-00"), None);
        assert_eq!(
            (
                address("01-02"),
                address("01-02-03-04-05-06-07"),
                address("")
            ),
            (None, None, None)
        );
    }

    #[test]
    fn macos_has_every_method_we_call() {
        let has = |class: &AnyClass, selectors: &[objc2::runtime::Sel]| {
            for s in selectors {
                assert!(class.instance_method(*s).is_some(), "{class} {s}");
            }
        };
        has(
            CBCentralManager::class(),
            &[
                sel!(initWithDelegate:queue:),
                sel!(setDelegate:),
                sel!(state),
                sel!(scanForPeripheralsWithServices:options:),
                sel!(stopScan),
                sel!(connectPeripheral:options:),
                sel!(cancelPeripheralConnection:),
            ],
        );
        has(
            CBPeripheral::class(),
            &[
                sel!(setDelegate:),
                sel!(services),
                sel!(identifier),
                sel!(discoverServices:),
                sel!(discoverCharacteristics:forService:),
                sel!(setNotifyValue:forCharacteristic:),
                sel!(writeValue:forCharacteristic:type:),
                sel!(canSendWriteWithoutResponse),
            ],
        );
        has(CBCharacteristic::class(), &[sel!(value), sel!(UUID)]);
        has(CBService::class(), &[sel!(characteristics)]);
        has(CBUUID::class(), &[sel!(UUIDString)]);
        has(IOBluetoothHostController::class(), &[sel!(addressAsString)]);
        assert!(
            IOBluetoothHostController::class()
                .class_method(sel!(defaultController))
                .is_some()
        );
        // What the framework will call on us is written as it writes it.
        for (s, arguments) in [
            (sel!(centralManagerDidUpdateState:), 3),
            (
                sel!(centralManager:didDiscoverPeripheral:advertisementData:RSSI:),
                6,
            ),
            (sel!(peripheral:didUpdateValueForCharacteristic:error:), 5),
        ] {
            assert_eq!(
                Delegate::class()
                    .instance_method(s)
                    .unwrap()
                    .arguments_count(),
                arguments
            );
        }
    }
}
