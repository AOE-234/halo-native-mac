//! Which device the sound goes to: the Mac's own choice, with one exception that the app decides once, at its start.
//!
//! Hotbar, macOS and the player change the Mac's output, and the sound goes along. Only while the Mac is on its own
//! speakers although headphones or the screen's speakers are connected, this program plays there ([`Route`]). The Mac's
//! setting is never touched. Whatever somebody chooses on the Mac wins, until macOS itself falls back to the speakers
//! because the chosen device has gone, as with AirPods that are taken out.
//!
//! The menu begins ([`begin`]) and hands what it knows to each match ([`state`]). Both hear every change.
use crate::{clock, output::LOST};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::*},
    },
};

/// The Mac's own speakers. The headphone jack is a device of its own.
const SPEAKERS: &str = "BuiltInSpeakerDevice";

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

/// A device that can play.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Player {
    id: u32,
    /// The same in every program and after every start.
    uid: String,
    name: String,
    /// `kAudioDevicePropertyTransportType`
    way: [u8; 4],
}

/// A monitor or television.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    /// Its maker and model in eight digits, as it says itself. The uid of its sound output begins with them. Empty: unknown.
    pub model: String,
}
impl Screen {
    /// Whether this output is the screen's own.
    fn plays(&self, p: &Player) -> bool {
        let begins = p.uid.get(..self.model.len());
        let same = begins.is_some_and(|b| b.eq_ignore_ascii_case(&self.model));
        same && !self.model.is_empty() || p.name == self.name
    }
}
/// On a cable that a picture goes through too.
fn is_a_screens(p: &Player) -> bool {
    matches!(&p.way, b"hdmi" | b"dprt")
}

/// The device this program plays on by itself, or `None` to go along with the Mac. `now`: the device the Mac plays on.
/// `screen`: the monitor or television that the app is on, if it is on one. Only its own output counts: macOS cannot tell
/// whether there are speakers behind one, so nothing is taken just because it is the only one. `speakers`: the player
/// wants the Mac's own instead of a screen's. Headphones come first in both.
///
/// USB is left out: a controller on a cable can be a sound device too. If the Mac plays on it, so do we.
fn choose<'a>(
    now: &str,
    there: &'a [Player],
    screen: Option<&Screen>,
    speakers: bool,
) -> Option<&'a Player> {
    let silent = speakers && there.iter().any(|p| p.uid == now && is_a_screens(p));
    if now != SPEAKERS && !silent {
        return None;
    }
    let worn = |p: &&Player| match &p.way {
        b"blue" | b"blea" => true,
        b"bltn" => p.uid != SPEAKERS,
        _ => false,
    };
    let on_screen = || {
        let own = |p: &&Player| is_a_screens(p) && screen.is_some_and(|s| s.plays(p));
        there.iter().find(own)
    };
    let other = || match speakers {
        true => there.iter().find(|p| silent && p.uid == SPEAKERS),
        false => on_screen(),
    };
    there.iter().find(worn).or_else(other)
}

/// What one program tells the next one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The monitor or television the app is on.
    pub screen: Option<Screen>,
    /// The player wants the Mac's speakers instead of a screen's.
    pub speakers: bool,
    /// Nobody has chosen an output on the Mac since the app was opened, or it is no longer there.
    pub free: bool,
    /// The uid of the device the Mac plays on.
    pub mac: String,
}

/// How long this kind of device may take until it wants sound for the first time, in nanoseconds. Bluetooth headphones may
/// have to be woken, or fetched from another device of the player's.
fn patience(way: [u8; 4]) -> u64 {
    match &way {
        b"blue" | b"blea" => 2 * LOST,
        _ => LOST,
    }
}
/// The same for the device with this number, or for the one the Mac plays on if it is 0. Asks Core Audio.
pub(crate) fn begins_within(id: u32) -> u64 {
    let id = match id {
        0 => number(SYSTEM, DEFAULT_OUTPUT, ANYWHERE).unwrap_or_default(),
        id => id,
    };
    number(id, WAY, ANYWHERE).map_or(LOST, |way| patience(way.to_be_bytes()))
}

/// So long after a change macOS may say that the old device has gone.
const FALLS_BACK: u64 = 3_000_000_000;

/// Decides again at every change.
#[derive(Debug, Default)]
struct Route {
    state: State,
    /// What the Mac played on before, and when that changed.
    before: Option<(String, u64)>,
    /// These did not play, by number. One that comes back has another number.
    refused: Vec<u32>,
}
impl Route {
    /// The app is on another screen, and what is its own choice goes along. False: nothing is new.
    fn go_to(&mut self, screen: Option<Screen>) -> bool {
        let new = self.state.screen != screen;
        self.state.screen = screen;
        new
    }
    /// The same for what the player wants.
    fn set_speakers(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.state.speakers, on) != on
    }
    /// `mac`: the uid of the device the Mac plays on. Gives the number of ours, or 0 to go along.
    fn look(&mut self, mac: &str, there: &[Player], now: u64) -> u32 {
        // For a moment there may be none. That is nobody's choice.
        if mac.is_empty() {
            return 0;
        }
        if mac != self.state.mac {
            let before = std::mem::replace(&mut self.state.mac, mac.into());
            self.before = Some((before, now));
            self.state.free = false;
        }
        if let Some((before, at)) = &self.before
            && mac == SPEAKERS
            && now.saturating_sub(*at) <= FALLS_BACK
            && !there.iter().any(|p| p.uid == *before)
        {
            (self.before, self.state.free) = (None, true);
        }
        self.refused.retain(|id| there.iter().any(|p| p.id == *id));
        // What was chosen on the Mac wins, but a screen's output only until the player says in Halo that it is silent.
        if !self.state.free && (!self.state.speakers || mac == SPEAKERS) {
            return 0;
        }
        let mut good = there.to_vec();
        good.retain(|p| !self.refused.contains(&p.id));
        let State {
            screen, speakers, ..
        } = &self.state;
        choose(mac, &good, screen.as_ref(), *speakers).map_or(0, |p| p.id)
    }
}

/// 0: the Mac's own choice.
static WANTED: AtomicU32 = AtomicU32::new(0);
/// `None`: no menu has begun, and everything goes along with the Mac.
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);

/// The device that sound belongs to now, by its number in this program. 0: wherever the Mac plays.
pub fn wanted() -> u32 {
    WANTED.load(Relaxed)
}

fn route() -> MutexGuard<'static, Option<Route>> {
    ROUTE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at the Mac's devices, after `change`. Core Audio may take long to answer, so nobody who only wants to know the
/// [`state`] waits for that.
fn look(change: impl FnOnce(&mut Option<Route>)) {
    /// One after the other, or an older answer would count last.
    static LOOKS: Mutex<()> = Mutex::new(());
    let _turn = LOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    change(&mut route());
    if route().is_none() {
        return;
    }
    let (mac, there) = (current().1, players());
    if let Some(route) = &mut *route() {
        WANTED.store(route.look(&mac, &there, clock::now()), Relaxed);
    }
}

/// For the start of the app, with the monitor or television that it is on. Does not wait for Core Audio.
pub fn begin(screen: Option<Screen>, speakers: bool) {
    std::thread::spawn(move || {
        go_on(State {
            screen,
            speakers,
            free: true,
            mac: current().1,
        });
    });
}

/// The app is on this monitor or television now, or on none. Does not wait for Core Audio.
pub fn on_screen(screen: Option<Screen>) {
    let new = route().as_mut().is_some_and(|r| r.go_to(screen));
    if new {
        std::thread::spawn(|| look(|_| {}));
    }
}

/// What the player wants instead of a screen's output. For every turn. Does not wait for Core Audio.
pub fn use_speakers(on: bool) {
    let new = route().as_mut().is_some_and(|r| r.set_speakers(on));
    if new {
        std::thread::spawn(|| look(|_| {}));
    }
}

/// For a match: what the menu's [`state`] was. The Mac may have moved on meanwhile.
pub fn go_on(state: State) {
    if listen() {
        look(|route| {
            *route = Some(Route {
                state,
                ..Route::default()
            });
        });
    }
}

static HELD: AtomicBool = AtomicBool::new(false);
/// While this is on no device is opened: a match that is loaded before anybody plays it makes no sound, and does not keep
/// the Mac or its headphones awake. Sound that was asked for meanwhile gets its device soon after it is off.
pub fn hold(on: bool) {
    HELD.store(on, Release);
}
pub(crate) fn is_held() -> bool {
    HELD.load(Acquire)
}

/// What a match has to be told.
pub fn state() -> Option<State> {
    route().as_ref().map(|r| r.state.clone())
}

/// This device was taken and does not play. The next best one, or the Mac's, takes over until it comes back.
pub(crate) fn refuse(id: u32) {
    look(|route| {
        if let Some(route) = route {
            route.refused.push(id);
        }
    });
}

/// The name of the device that is heard now. Empty when there is none. Asks Core Audio, so not on a thread that has a page
/// to paint.
pub fn name() -> String {
    match wanted() {
        0 => current().0,
        id => text(id, NAME).unwrap_or_default(),
    }
}

// --- Core Audio ---

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}
type Listener = unsafe extern "C" fn(u32, u32, *const Address, *mut c_void) -> i32;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        what: *const Address,
        more: u32,
        about: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        what: *const Address,
        more: u32,
        about: *const c_void,
        size: *mut u32,
        into: *mut c_void,
    ) -> i32;
    fn AudioObjectAddPropertyListener(
        object: u32,
        what: *const Address,
        listener: Listener,
        context: *mut c_void,
    ) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetCString(text: *const c_void, into: *mut c_char, room: isize, kind: u32) -> u8;
    fn CFRelease(object: *const c_void);
}

const SYSTEM: u32 = 1;
const DEVICES: u32 = code(b"dev#");
const DEFAULT_OUTPUT: u32 = code(b"dOut");
const NAME: u32 = code(b"lnam");
const UID_OF: u32 = code(b"uid ");
const WAY: u32 = code(b"tran");
const ALIVE: u32 = code(b"livn");
/// `kAudioDevicePropertyDeviceCanBeDefaultDevice`: a microphone has no such output.
const CAN_PLAY: u32 = code(b"dflt");
const ANYWHERE: u32 = code(b"glob");
const OUTPUT: u32 = code(b"outp");

fn at(selector: u32, scope: u32) -> Address {
    Address {
        selector,
        scope,
        element: 0,
    }
}

fn number(object: u32, selector: u32, scope: u32) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    let what = at(selector, scope);
    let into = (&raw mut value).cast();
    // SAFETY: a number of four bytes is asked for, and there is room for one.
    let status = unsafe { AudioObjectGetPropertyData(object, &what, 0, null(), &mut size, into) };
    (status == 0 && size == 4).then_some(value)
}

fn text(object: u32, selector: u32) -> Option<String> {
    const UTF_8: u32 = 0x0800_0100;
    let (mut value, mut size) = (null::<c_void>(), 8u32);
    let what = at(selector, ANYWHERE);
    let mut room = [0 as c_char; 512];
    // SAFETY: a string is asked for, which is ours afterwards, and `room` ends with a zero when it was filled.
    unsafe {
        let into = (&raw mut value).cast();
        let status = AudioObjectGetPropertyData(object, &what, 0, null(), &mut size, into);
        if status != 0 || value.is_null() {
            return None;
        }
        let filled = CFStringGetCString(value, room.as_mut_ptr(), room.len() as isize, UTF_8);
        CFRelease(value);
        (filled != 0).then(|| CStr::from_ptr(room.as_ptr()).to_string_lossy().into_owned())
    }
}

/// Name and uid of the device the Mac plays on.
fn current() -> (String, String) {
    let id = number(SYSTEM, DEFAULT_OUTPUT, ANYWHERE).filter(|&id| id != 0);
    let of = |what| id.and_then(|id| text(id, what)).unwrap_or_default();
    (of(NAME), of(UID_OF))
}

fn players() -> Vec<Player> {
    let what = at(DEVICES, ANYWHERE);
    let mut size = 0;
    // SAFETY: asks how much there is to say, then takes no more than there is room for.
    let ids = unsafe {
        if AudioObjectGetPropertyDataSize(SYSTEM, &what, 0, null(), &mut size) != 0 {
            return vec![];
        }
        let mut ids = vec![0u32; size as usize / 4];
        size = size_of_val(&ids[..]) as u32;
        let into = ids.as_mut_ptr().cast();
        if AudioObjectGetPropertyData(SYSTEM, &what, 0, null(), &mut size, into) != 0 {
            return vec![];
        }
        ids.truncate(size as usize / 4);
        ids
    };
    let look = |id| {
        let plays = number(id, ALIVE, ANYWHERE)? == 1 && number(id, CAN_PLAY, OUTPUT)? == 1;
        plays.then_some(Player {
            id,
            uid: text(id, UID_OF)?,
            name: text(id, NAME).unwrap_or_default(),
            way: number(id, WAY, ANYWHERE)?.to_be_bytes(),
        })
    };
    ids.into_iter().filter_map(look).collect()
}

/// Hears from now on when the Mac's output is changed, and when a device comes or goes. False: macOS refused, and then
/// nothing is played anywhere but where the Mac plays.
fn listen() -> bool {
    static LISTENING: OnceLock<bool> = OnceLock::new();
    *LISTENING.get_or_init(|| {
        [DEFAULT_OUTPUT, DEVICES].into_iter().all(|what| {
            // SAFETY: `changed` needs no context and is there for as long as the program.
            unsafe {
                AudioObjectAddPropertyListener(SYSTEM, &at(what, ANYWHERE), changed, null_mut())
                    == 0
            }
        })
    })
}

/// On a thread of Core Audio. The outputs notice it by themselves: `Unit::is_elsewhere`.
unsafe extern "C" fn changed(_: u32, _: u32, _: *const Address, _: *mut c_void) -> i32 {
    look(|_| {});
    0
}

#[cfg(test)]
mod tests;
