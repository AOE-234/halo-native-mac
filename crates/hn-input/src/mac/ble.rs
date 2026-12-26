//! Bluetooth for Switch 2 controllers, which macOS does not pair itself: finds them, connects them, and moves bytes.
//!
//! macOS ends a program that touches Bluetooth without a sentence for the player in its Info.plist
//! (`NSBluetoothAlwaysUsageDescription`), so without one nothing here starts. It asks the player the first time, so it
//! starts by itself only when they have said yes before, and otherwise when they open the guide for these controllers.
//!
//! All of CoreBluetooth's objects stay on one queue. Everybody else sends to it.
use super::{
    cf::arc4random_buf,
    runner::{Inbox, Msg, fast_queue, new_link},
};
use crate::{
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
        Arc,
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

/// How much to listen. Listening takes air time from the controllers that play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Need {
    pub guide_open: bool,
    pub in_match: bool,
    /// Somebody has a controller.
    pub playing: bool,
    /// One dropped off a moment ago.
    pub missing: bool,
}
const PULSE: Duration = Duration::from_millis(400);
const EVERY: Duration = Duration::from_secs(12);
/// Whether to listen now, and when to look again. `at`: time since the listening in turns began.
fn listen(need: Need, at: Duration) -> (bool, Duration) {
    let look = Duration::from_millis(1500);
    if need.guide_open || need.missing || !need.playing && !need.in_match {
        return (true, look);
    }
    if need.in_match {
        return (false, look);
    }
    // In the menus with everyone there: a thirtieth of the time is enough to be joined by a friend.
    let turn = Duration::from_nanos((at.as_nanos() % EVERY.as_nanos()) as u64);
    if turn < PULSE {
        (true, PULSE - turn)
    } else {
        (false, EVERY - turn)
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
    need: Need,
    lost: Option<Instant>,
    turns: Option<Instant>,
    scanning: bool,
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
        let missing = air
            .lost
            .is_some_and(|at| at.elapsed() < Duration::from_secs(60));
        let turns = air.turns.get_or_insert_with(Instant::now).elapsed();
        let (on, next) = listen(
            Need {
                missing,
                ..air.need
            },
            turns,
        );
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
        if welcome == Welcome::No || lately || air.sessions.iter().any(|s| *s.peripheral == *p) {
            return;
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
            let changed = std::mem::replace(&mut this.ivars().air.borrow_mut().need, need) != need;
            if changed {
                this.scan();
            }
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
