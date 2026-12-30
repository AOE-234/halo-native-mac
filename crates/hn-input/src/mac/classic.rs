//! Classic Bluetooth, for the controllers of PlayStation and Switch 1: searches for those that are calling, and pairs the
//! one it is told to, through macOS's own IOBluetooth. What may be paired is decided in [`finding`](crate::finding) and
//! looked at here once more.
//!
//! What must never be called from this app, on any device: `remove`, `closeConnection`, `openConnection` on one that this
//! app has not paired a moment ago, `requestAuthentication`, or anything that switches Bluetooth on or off. A pairing
//! that has worked is not stopped either: that would hang up, and some controllers then switch off.
//!
//! All of it is on the main thread, whose run loop brings the answers. Without the player's yes to Bluetooth nothing here
//! starts, because macOS would end the program or ask in the middle of an evening.
use super::ble;
use crate::finding::{Caller, Listed, Pair, Rounds, Spot, controller, listed_controller};
use crate::pairing::Bluetooth;
use objc2::{
    AnyThread, DefinedClass, Encode, Encoding, MainThreadMarker, MainThreadOnly, RefEncode,
    define_class, extern_class, msg_send, rc::Retained, runtime::NSObject,
};
use objc2_foundation::{NSArray, NSString};
use std::{
    cell::RefCell,
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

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
    IOBluetoothDevice,
    IOBluetoothDeviceInquiry,
    IOBluetoothDevicePair
);

/// How long macOS searches in one round. The names come after that, which takes a moment more.
const ROUND: u8 = 5;
/// macOS holds back a program that searches again at once.
const PAUSE: Duration = Duration::from_millis(1500);
/// More questions than this for a code are a no.
const CODES: u8 = 2;
/// A search that was told to stop has so long to say that it has. After that it is not waited for any more.
const LAST_WORD: Duration = Duration::from_secs(5);

/// Is never freed: macOS may still be inside one of its own calls, and whether freeing it hangs up is not written
/// anywhere. Some bytes for each controller.
struct Kept<T>(ManuallyDrop<Retained<T>>);
impl<T> Kept<T> {
    fn new(it: Retained<T>) -> Self {
        Self(ManuallyDrop::new(it))
    }
}
impl<T> std::ops::Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
/// `BluetoothPINCode`.
#[repr(C)]
struct PinCode([u8; 16]);
// SAFETY: a struct with one array of bytes, as Bluetooth.h has it.
unsafe impl Encode for PinCode {
    const ENCODING: Encoding =
        Encoding::Struct("BluetoothPINCode", &[Encoding::Array(16, &Encoding::UChar)]);
}
// SAFETY: the same.
unsafe impl RefEncode for PinCode {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}
const LOOK_AT_LIST: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    /// Whether to search at all.
    search: bool,
    /// The search, while it runs.
    inquiry: Option<Retained<IOBluetoothDeviceInquiry>>,
    /// Since when it is to stop.
    stopping: Option<Instant>,
    gentle: bool,
    next: Option<Instant>,
    rounds: Rounds,
    found: Vec<(Spot, Retained<IOBluetoothDevice>)>,
    /// To be paired as soon as the search has ended.
    wanted: Option<Spot>,
    pairing: Option<Kept<IOBluetoothDevicePair>>,
    result: Pair,
    /// The one that was paired last. No other may be called.
    paired: Option<Retained<IOBluetoothDevice>>,
    /// How often its code was asked for. macOS may try twice by itself.
    codes: u8,
    listed: Vec<Listed>,
    looked: Option<Instant>,
}
impl State {
    /// The search has been told to stop and never said a word. Without this no other would ever begin.
    fn is_stuck(&self, now: Instant) -> bool {
        self.stopping.is_some_and(|since| now - since >= LAST_WORD)
    }
}

define_class!(
    // SAFETY: NSObject has no conditions for its subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HnInputClassic"]
    #[ivars = RefCell<State>]
    struct Delegate;

    // IOBluetoothDeviceInquiryDelegate's and IOBluetoothDevicePairDelegate's, with the headers' signatures.
    impl Delegate {
        #[unsafe(method(deviceInquiryDeviceFound:device:))]
        fn found(&self, _inquiry: &IOBluetoothDeviceInquiry, device: &IOBluetoothDevice) {
            self.heard(device);
        }
        #[unsafe(method(deviceInquiryDeviceNameUpdated:device:devicesRemaining:))]
        fn named(&self, _inquiry: &IOBluetoothDeviceInquiry, device: &IOBluetoothDevice, _left: u32) {
            self.heard(device);
        }
        #[unsafe(method(deviceInquiryComplete:error:aborted:))]
        fn complete(&self, _inquiry: &IOBluetoothDeviceInquiry, _error: i32, _aborted: bool) {
            // Not freed in the middle of its own call.
            let pause = if self.ivars().borrow().gentle { Duration::from_secs(10) } else { PAUSE };
            self.round_is_over(pause);
        }
        #[unsafe(method(devicePairingUserConfirmationRequest:numericValue:))]
        fn confirm(&self, pair: &IOBluetoothDevicePair, _number: u32) {
            // A controller has no screen to compare a number on. Which one it is was settled before.
            // SAFETY: the header's signature.
            let _: () = unsafe { msg_send![pair, replyUserConfirmation: true] };
        }
        #[unsafe(method(devicePairingPINCodeRequest:))]
        fn code(&self, pair: &IOBluetoothDevicePair) {
            let mut s = self.ivars().borrow_mut();
            s.codes = s.codes.saturating_add(1);
            let again = s.codes > CODES;
            drop(s);
            if again {
                return self.give_up();
            }
            let mut zeros = PinCode([0; 16]);
            zeros.0[..4].copy_from_slice(b"0000");
            // SAFETY: the header's signature. The code is copied during the call.
            let _: () = unsafe { msg_send![pair, replyPINCode: 4usize, PINCode: &mut zeros] };
        }
        #[unsafe(method(devicePairingUserPasskeyNotification:passkey:))]
        fn passkey(&self, _pair: &IOBluetoothDevicePair, _number: u32) {
            // That is for a keyboard: nobody can type it on a controller.
            self.give_up();
        }
        #[unsafe(method(connectionComplete:status:))]
        fn called(&self, _device: &IOBluetoothDevice, _status: i32) {}
        #[unsafe(method(devicePairingFinished:error:))]
        fn finished(&self, _pair: &IOBluetoothDevicePair, error: i32) {
            let mut s = self.ivars().borrow_mut();
            let over = s.pairing.take();
            let kept = s.paired.as_deref().is_some_and(is_paired);
            // What the Mac has kept is paired, whatever the number says.
            s.result = if error == 0 || kept { Pair::Made } else { Pair::Failed };
            if s.result == Pair::Made
                && let Some(spot) = s.paired.as_deref().and_then(spot_of)
            {
                s.rounds.paired(spot);
            }
            drop(s);
            if let Some(pair) = over {
                // SAFETY: the header's signature.
                let _: () = unsafe { msg_send![&*pair, setDelegate: None::<&NSObject>] };
            }
        }
    }
);

/// Frees it on the main queue, after the call that is running now.
fn let_go(inquiry: Option<Retained<IOBluetoothDeviceInquiry>>) {
    if let Some(inquiry) = inquiry {
        // SAFETY: the header's signature. It does not keep its delegate, and may live a little longer than that.
        let _: () = unsafe { msg_send![&inquiry, setDelegate: None::<&NSObject>] };
        let _ = Retained::autorelease_ptr(inquiry);
    }
}

fn spot_of(device: &IOBluetoothDevice) -> Option<Spot> {
    // SAFETY: the header's signature.
    let text: Option<Retained<NSString>> = unsafe { msg_send![device, addressString] };
    Spot::of_address(&text?.to_string())
}
fn name_of(device: &IOBluetoothDevice) -> String {
    // SAFETY: the header's signature.
    let name: Option<Retained<NSString>> = unsafe { msg_send![device, name] };
    name.map(|n| n.to_string()).unwrap_or_default()
}
fn class_of(device: &IOBluetoothDevice) -> u32 {
    // SAFETY: the header's signature.
    unsafe { msg_send![device, classOfDevice] }
}
fn is_paired(device: &IOBluetoothDevice) -> bool {
    // SAFETY: the header's signature.
    unsafe { msg_send![device, isPaired] }
}
fn is_connected(device: &IOBluetoothDevice) -> bool {
    // SAFETY: the header's signature.
    unsafe { msg_send![device, isConnected] }
}

impl Delegate {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(RefCell::default());
        // SAFETY: NSObject's own initialiser.
        unsafe { msg_send![super(this), init] }
    }
    fn heard(&self, device: &IOBluetoothDevice) {
        let Some(spot) = spot_of(device) else { return };
        let (name, class, known) = (name_of(device), class_of(device), is_paired(device));
        let mut s = self.ivars().borrow_mut();
        if !s.search {
            return;
        }
        s.rounds.hear(spot, &name, class, known);
        // Everybody else's things are not kept.
        if controller(&name, class).is_some() && s.found.iter().all(|(known, _)| *known != spot) {
            // SAFETY: a live object.
            let kept = unsafe { Retained::retain(std::ptr::from_ref(device).cast_mut()) };
            s.found.extend(kept.map(|d| (spot, d)));
        }
    }
    fn begin_round(&self) {
        // SAFETY: the headers' signatures.
        let length = if self.ivars().borrow().gentle {
            2
        } else {
            ROUND
        };
        let inquiry: Option<Retained<IOBluetoothDeviceInquiry>> = unsafe {
            let this = msg_send![IOBluetoothDeviceInquiry::alloc(), initWithDelegate: self];
            if let Some(inquiry) = &this {
                let inquiry: &IOBluetoothDeviceInquiry = inquiry;
                let _: () = msg_send![inquiry, setInquiryLength: length];
                let _: () = msg_send![inquiry, setUpdateNewDeviceNames: true];
            }
            this
        };
        let Some(inquiry) = inquiry else { return };
        {
            let mut s = self.ivars().borrow_mut();
            s.rounds.begin();
            s.inquiry = Some(inquiry.clone());
        }
        // Not while the state is borrowed: it may answer before this returns.
        // SAFETY: the header's signature.
        let refused: i32 = unsafe { msg_send![&inquiry, start] };
        if refused != 0 {
            self.round_is_over(2 * PAUSE);
        }
    }
    /// It has ended, was refused, or is not waited for any more.
    fn round_is_over(&self, pause: Duration) {
        let mut s = self.ivars().borrow_mut();
        (s.next, s.stopping) = (Some(Instant::now() + pause), None);
        let over = s.inquiry.take();
        drop(s);
        let_go(over);
    }
    fn end_round(&self) {
        let running = self.ivars().borrow().inquiry.clone();
        if let Some(inquiry) = running {
            let mut s = self.ivars().borrow_mut();
            s.stopping.get_or_insert_with(Instant::now);
            drop(s);
            // SAFETY: the header's signature. Its last word comes to `complete`.
            let _: i32 = unsafe { msg_send![&inquiry, stop] };
        }
    }
    fn begin_pairing(&self, spot: Spot) {
        let device = {
            let s = self.ivars().borrow();
            let found = s.found.iter().find(|(known, _)| *known == spot);
            found.map(|(_, device)| device.clone())
        };
        // A last look. Since it was heard the Mac may have come to know it in another way.
        let device = device.filter(|d| {
            controller(&name_of(d), class_of(d)).is_some() && !is_paired(d) && !is_connected(d)
        });
        {
            let mut s = self.ivars().borrow_mut();
            (s.paired, s.codes) = (device.clone(), 0);
        }
        let pair: Option<Retained<IOBluetoothDevicePair>> = device.and_then(|device| {
            // SAFETY: the header's signature.
            unsafe { msg_send![<IOBluetoothDevicePair as objc2::ClassType>::class(), pairWithDevice: &*device] }
        });
        let Some(pair) = pair else {
            self.ivars().borrow_mut().result = Pair::Failed;
            return;
        };
        {
            let mut s = self.ivars().borrow_mut();
            (s.result, s.pairing) = (Pair::Busy, Some(Kept::new(pair.clone())));
        }
        // SAFETY: the header's signatures.
        let refused: i32 = unsafe {
            let _: () = msg_send![&pair, setDelegate: self];
            msg_send![&pair, start]
        };
        if refused != 0 {
            let mut s = self.ivars().borrow_mut();
            (s.result, s.pairing) = (Pair::Failed, None);
        }
    }
    /// Opens the link of the one that was paired this moment, if it is not there.
    fn call(&self) {
        let s = self.ivars().borrow();
        let ours = s.paired.clone().filter(|_| s.result == Pair::Made);
        drop(s);
        if let Some(just_paired) = ours.filter(|d| is_paired(d) && !is_connected(d)) {
            // SAFETY: the header's signature. The answer comes to `connectionComplete`; whether it helped, the hub sees.
            let _: i32 = unsafe { msg_send![&just_paired, openConnection: self] };
        }
    }
    fn give_up(&self) {
        let mut s = self.ivars().borrow_mut();
        s.wanted = None;
        let (pair, busy) = (s.pairing.take(), s.result == Pair::Busy);
        if busy {
            s.result = Pair::Failed
        }
        drop(s);
        let Some(pair) = pair else { return };
        // SAFETY: the header's signatures.
        unsafe {
            let _: () = msg_send![&*pair, setDelegate: None::<&NSObject>];
            let device: Option<Retained<IOBluetoothDevice>> = msg_send![&*pair, device];
            // It may have worked in this very moment, and then nobody hangs up on it.
            if device.is_some_and(|d| !is_paired(&d) && !is_connected(&d)) {
                let _: () = msg_send![&*pair, stop];
            }
        }
    }
    fn list(&self) -> Vec<Listed> {
        // SAFETY: the header's signature.
        let all: Option<Retained<NSArray<IOBluetoothDevice>>> = unsafe {
            msg_send![
                <IOBluetoothDevice as objc2::ClassType>::class(),
                pairedDevices
            ]
        };
        let one = |d: Retained<IOBluetoothDevice>| {
            let name = name_of(&d);
            Some(Listed {
                spot: spot_of(&d)?,
                kind: listed_controller(&name, class_of(&d))?,
                name,
                connected: is_connected(&d),
            })
        };
        all.iter().flatten().filter_map(one).collect()
    }
}

/// Main thread only.
pub struct Classic {
    delegate: Option<Retained<Delegate>>,
}
impl Classic {
    /// Touches nothing yet.
    pub fn new() -> Self {
        Self { delegate: None }
    }
    fn delegate(&mut self) -> Option<&Delegate> {
        if self.delegate.is_none() && ble::state() == Bluetooth::On {
            self.delegate = MainThreadMarker::new().map(Delegate::new);
        }
        self.delegate.as_deref()
    }
    pub fn searching(&self) -> bool {
        self.delegate
            .as_ref()
            .is_some_and(|d| d.ivars().borrow().search)
    }
    pub fn search(&mut self, on: bool) {
        if let Some(d) = self.delegate() {
            d.ivars().borrow_mut().search = on;
            if !on {
                d.end_round();
            }
        }
    }
    /// Begins once the search has ended.
    pub fn pair(&mut self, spot: Spot) {
        if let Some(d) = self.delegate() {
            let mut s = d.ivars().borrow_mut();
            (s.wanted, s.result) = (Some(spot), Pair::Busy);
        }
    }
    pub fn call(&mut self) {
        if let Some(d) = &self.delegate {
            d.call();
        }
    }
    pub fn give_up(&mut self) {
        if let Some(d) = &self.delegate {
            d.give_up();
        }
    }
    /// Ends everything, and forgets who was heard.
    pub fn stop(&mut self) {
        self.search(false);
        self.give_up();
        if let Some(d) = &self.delegate {
            let mut s = d.ivars().borrow_mut();
            (s.rounds, s.result, s.looked) = (Rounds::default(), Pair::None, None);
            s.paired = None;
            s.found.clear();
        }
    }
    /// Some times a second while the page is open: goes on with whatever is next.
    pub fn look(&mut self, gentle: bool) -> (Vec<Caller>, Pair, Vec<Listed>) {
        let Some(d) = self.delegate() else {
            return Default::default();
        };
        let now = Instant::now();
        d.ivars().borrow_mut().gentle = gentle;
        if d.ivars().borrow().is_stuck(now) {
            d.round_is_over(Duration::ZERO);
        }
        let (running, search, wanted, next, old) = {
            let s = d.ivars().borrow();
            let old = s.looked.is_none_or(|at| now - at > LOOK_AT_LIST);
            (s.inquiry.is_some(), s.search, s.wanted, s.next, old)
        };
        if !running {
            if let Some(spot) = wanted {
                d.ivars().borrow_mut().wanted = None;
                d.begin_pairing(spot);
            } else if search && next.is_none_or(|at| now >= at) {
                d.begin_round();
            }
        }
        if old {
            let list = d.list();
            let mut s = d.ivars().borrow_mut();
            (s.listed, s.looked) = (list, Some(now));
        }
        let s = d.ivars().borrow();
        (s.rounds.callers(), s.result, s.listed.clone())
    }
}
impl Drop for Classic {
    fn drop(&mut self) {
        self.stop();
        // A search that has not said its last word must not say it to nobody.
        if let Some(d) = &self.delegate {
            let over = d.ivars().borrow_mut().inquiry.take();
            let_go(over);
        }
    }
}

#[cfg(test)]
mod tests;
