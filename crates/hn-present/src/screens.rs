//! Which screen the app opens on. Decisions over plain lists: the
//! tests make the screens up.
//!
//! Only the start decides. Later the window stays wherever the player or macOS puts it.
pub use crate::keeper::{Change, Keeper};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSScreen;
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CGSize};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayIsBuiltin, CGDisplayModelNumber, CGDisplayScreenSize,
    CGDisplayVendorNumber, CGMainDisplayID,
};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::NonNull,
};

/// The invisible screen that macOS makes up when none is left has this maker, "unkn".
const STAND_IN: u32 = u32::from_be_bytes(*b"unkn");

/// What [`at_start`] looks at.
#[derive(Clone, Copy, Debug)]
struct Found {
    id: CGDirectDisplayID,
    built_in: bool,
    maker: u32,
    /// It hangs on a connector of this Mac. AirPlay and screens that a program makes up do not.
    connected: bool,
    /// In real dots.
    dots: u64,
    /// In square millimetres, as the screen says.
    area: f64,
    /// The one with the menu bar.
    main: bool,
}

/// The monitor or television that is connected; of two the one with more dots, of two alike the larger, then macOS's
/// main one. Without any, macOS's main one, which is the Mac's own.
fn at_start(there: &[Found]) -> Option<CGDirectDisplayID> {
    let seen = || there.iter().filter(|s| s.maker != STAND_IN || s.built_in);
    let outside = seen().filter(|s| !s.built_in && s.connected);
    let size = |a: &&Found, b: &&Found| {
        let by_area = || a.area.total_cmp(&b.area);
        a.dots
            .cmp(&b.dots)
            .then_with(by_area)
            .then(a.main.cmp(&b.main))
    };
    let any = || seen().max_by_key(|s| (s.main, s.built_in));
    outside.max_by(size).or_else(any).map(|s| s.id)
}

/// The screen for the app's start, and its name if it is a monitor or television.
pub fn first(mtm: MainThreadMarker) -> (Option<CGDirectDisplayID>, Option<String>) {
    let look = |screen: Retained<NSScreen>| {
        let id = screen.CGDirectDisplayID();
        let CGSize { width, height } = CGDisplayScreenSize(id);
        let (w, h) = crate::screen::dots_of(id);
        let found = Found {
            id,
            built_in: CGDisplayIsBuiltin(id),
            maker: CGDisplayVendorNumber(id),
            connected: is_connected(id),
            dots: u64::from(w) * u64::from(h),
            area: width * height,
            main: id == CGMainDisplayID(),
        };
        (found, screen.localizedName().to_string())
    };
    let all: Vec<_> = NSScreen::screens(mtm).into_iter().map(look).collect();
    let found: Vec<_> = all.iter().map(|(found, _)| *found).collect();
    let chosen = at_start(&found);
    let outside = |(f, _): &&(Found, String)| Some(f.id) == chosen && !f.built_in && f.connected;
    let name = all.iter().find(outside).map(|(_, name)| name.clone());
    (chosen, name)
}

/// The name of this screen and its [`model`], if it is a monitor or television that is connected.
pub fn outside(mtm: MainThreadMarker, id: CGDirectDisplayID) -> Option<(String, String)> {
    let mut all = NSScreen::screens(mtm).into_iter();
    let screen = all.find(|s| s.CGDirectDisplayID() == id)?;
    let seen = CGDisplayVendorNumber(id) != STAND_IN && !CGDisplayIsBuiltin(id);
    let name = || screen.localizedName().to_string();
    let its = || model(CGDisplayVendorNumber(id), CGDisplayModelNumber(id));
    (seen && is_connected(id)).then(|| (name(), its()))
}
/// Maker and model in eight digits, in the order in which a screen says them itself. macOS begins the uid of its sound
/// output with the same eight. Empty when the screen says nothing.
fn model(maker: u32, model: u32) -> String {
    match (u16::try_from(maker), u16::try_from(model)) {
        (Ok(maker), Ok(model)) if maker != 0 => format!("{maker:04X}{:04X}", model.swap_bytes()),
        _ => String::new(),
    }
}

/// So long after the start a television may still come, in seconds. macOS shows one that was just switched on late, and
/// says even later that it is connected.
pub const ARRIVES: f64 = 15.;

/// Looks once more for a television that comes just after the start, until the player does something about it.
#[derive(Debug)]
pub struct Arrival {
    on: Option<CGDirectDisplayID>,
    next: f64,
    over: bool,
}
impl Arrival {
    /// `on`: where the app has opened.
    pub fn new(on: Option<CGDirectDisplayID>) -> Self {
        Self {
            on,
            next: 0.,
            over: false,
        }
    }
    /// `on`: where the window is now. `find`: the monitor or television to be on, asked once a second. Gives it once.
    pub fn look(
        &mut self,
        on: Option<CGDirectDisplayID>,
        playing: bool,
        now: f64,
        find: impl FnOnce() -> Option<CGDirectDisplayID>,
    ) -> Option<CGDirectDisplayID> {
        self.over |= playing || on != self.on || now > ARRIVES;
        if self.over || now < self.next {
            return None;
        }
        self.next = now + 1.;
        let found = find()?;
        self.over = true;
        (Some(found) != on).then_some(found)
    }
}

/// The screens that somebody can see, with macOS's main one first.
pub(crate) fn visible(mtm: MainThreadMarker) -> Vec<CGDirectDisplayID> {
    let ids = NSScreen::screens(mtm).into_iter();
    ids.map(|s| s.CGDirectDisplayID())
        .filter(|&id| CGDisplayVendorNumber(id) != STAND_IN || CGDisplayIsBuiltin(id))
        .collect()
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Whether macOS knows a place in the Mac's hardware for it, as Hotbar asks. The call is not a public one, so it is
/// looked for: without it no screen passes, and the app opens on macOS's main one.
fn is_connected(id: CGDirectDisplayID) -> bool {
    const LIBRARY: &CStr = c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay";
    const NOW: c_int = 2;
    type About = unsafe extern "C" fn(CGDirectDisplayID) -> *mut CFDictionary;
    // SAFETY: a library of macOS and a name in it.
    let call = unsafe {
        let library = dlopen(LIBRARY.as_ptr(), NOW);
        if library.is_null() {
            return false;
        }
        dlsym(library, c"CoreDisplay_DisplayCreateInfoDictionary".as_ptr())
    };
    if call.is_null() {
        return false;
    }
    // SAFETY: it takes the number of a screen and gives a dictionary that is ours, or nothing. The key is a string, and
    // the value is only looked at as one after its type was asked for.
    unsafe {
        let call: About = std::mem::transmute(call);
        let Some(about) = NonNull::new(call(id)) else {
            return false;
        };
        let about: CFRetained<CFDictionary> = CFRetained::from_raw(about);
        let key = CFString::from_static_str("IODisplayLocation");
        let place = about.value((&raw const *key).cast());
        let place = place.cast::<objc2_core_foundation::CFType>().as_ref();
        let place = place.and_then(|p| p.downcast_ref::<CFString>());
        place.is_some_and(|p| p.length() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: Found = Found {
        id: 1,
        built_in: true,
        maker: 0x610,
        connected: true,
        dots: 3456 * 2234,
        area: 344. * 222.,
        main: false,
    };
    const DELL: Found = Found {
        id: 4,
        built_in: false,
        maker: 0x10ac,
        connected: true,
        dots: 3840 * 2160,
        area: 597. * 336.,
        main: false,
    };
    const TELEVISION: Found = Found {
        id: 5,
        maker: 0x1e6d,
        area: 1210. * 680.,
        ..DELL
    };
    fn main(screen: Found) -> Found {
        Found {
            main: true,
            ..screen
        }
    }

    #[test]
    fn a_connected_monitor_or_television_comes_first() {
        // Also when the menu bar is on the Mac's own screen, and wherever macOS lists it.
        assert_eq!(at_start(&[main(MAC), DELL]), Some(4));
        assert_eq!(at_start(&[TELEVISION, main(MAC)]), Some(5));
        assert_eq!(at_start(&[main(DELL), MAC]), Some(4));
        // The Mac's own is off.
        assert_eq!(at_start(&[main(DELL)]), Some(4));
        // An old television with fewer dots than the Mac.
        let old = Found {
            dots: 1920 * 1080,
            ..TELEVISION
        };
        assert_eq!(at_start(&[main(MAC), old]), Some(5));
    }
    #[test]
    fn without_one_the_mac_itself() {
        assert_eq!(at_start(&[main(MAC)]), Some(1));
        assert_eq!(at_start(&[]), None);
    }
    #[test]
    fn airplay_sidecar_and_made_up_screens_do_not_count() {
        for maker in [0x6170_706c, 0x610, 0xf0f0] {
            let other = Found {
                id: 9,
                maker,
                connected: false,
                dots: 7680 * 4320,
                ..TELEVISION
            };
            assert_eq!(at_start(&[main(MAC), other]), Some(1), "{maker:x}");
            assert_eq!(at_start(&[main(MAC), other, DELL]), Some(4), "{maker:x}");
            // It is macOS's main one: somebody wants to see everything there.
            assert_eq!(at_start(&[MAC, main(other)]), Some(9), "{maker:x}");
        }
        let stand_in = Found {
            id: 9,
            maker: 0x756e_6b6e,
            ..main(DELL)
        };
        assert_eq!(at_start(&[stand_in, MAC]), Some(1));
        assert_eq!(at_start(&[stand_in]), None);
    }
    #[test]
    fn of_two_the_larger_else_macos_main_one() {
        let small = Found {
            id: 6,
            dots: 1920 * 1080,
            area: 2e6,
            ..DELL
        };
        assert_eq!(at_start(&[main(MAC), small, DELL]), Some(4));
        assert_eq!(at_start(&[main(small), DELL, MAC]), Some(4));
        // As many dots: the television is larger.
        assert_eq!(at_start(&[main(DELL), TELEVISION]), Some(5));
        assert_eq!(at_start(&[TELEVISION, main(DELL)]), Some(5));
        // Two of the same.
        let twin = Found { id: 7, ..DELL };
        assert_eq!(at_start(&[main(DELL), twin]), Some(4));
        assert_eq!(at_start(&[DELL, main(twin)]), Some(7));
    }
    /// macOS keeps the sound output of a Dell as `10AC76A2-0000-0000-0101-010300000000` (the end is made up).
    #[test]
    fn a_screen_and_its_sound_output_begin_alike() {
        assert_eq!(model(0x10ac, 0xa276), "10AC76A2");
        assert_eq!(model(0x1e6d, 0x0007), "1E6D0700");
        // An old screen that says nothing, and the one that macOS makes up.
        assert!(model(0, 0).is_empty() && model(STAND_IN, 1).is_empty());
    }
    /// Asks about the screens that are really there, and changes nothing. None at all is fine.
    #[test]
    fn a_screen_of_this_mac_has_a_place_and_nothing_else_has() {
        assert!(!is_connected(0xdead_beef));
        let main = CGMainDisplayID();
        if CGDisplayIsBuiltin(main) || CGDisplayVendorNumber(main) == 0x10ac {
            assert!(is_connected(main));
        }
    }

    #[test]
    fn a_television_that_was_just_switched_on_is_found_a_little_later() {
        let none = || None;
        let tv = || Some(5);
        let open = || {
            let mut arrival = Arrival::new(Some(1));
            assert_eq!(arrival.look(Some(1), false, 0., none), None);
            arrival
        };
        let mut arrival = open();
        // Once a second is enough.
        assert_eq!(arrival.look(Some(1), false, 0.5, tv), None);
        assert_eq!(arrival.look(Some(1), false, 6., tv), Some(5));
        // Only once: whoever moves it back is left alone.
        assert_eq!(arrival.look(Some(1), false, 8., tv), None);
        // It came too late, the player has moved the window, or a match has begun.
        assert_eq!(open().look(Some(1), false, 15.1, tv), None);
        let mut moved = open();
        assert_eq!(moved.look(Some(2), false, 3., tv), None);
        assert_eq!(moved.look(Some(1), false, 5., tv), None);
        let mut playing = open();
        assert_eq!(playing.look(Some(1), true, 3., tv), None);
        assert_eq!(playing.look(Some(1), false, 5., tv), None);
        // The app is on a television already: another one that comes does not take it over.
        let mut there = Arrival::new(Some(4));
        assert_eq!(there.look(Some(4), false, 0., || Some(4)), None);
        assert_eq!(there.look(Some(4), false, 5., tv), None);
    }
}
