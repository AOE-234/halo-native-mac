//! The screen that the lobby's window covers. The app says which one at the start. Then it is wherever a player, or macOS,
//! puts the window: nothing here brings it back.
use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_core_graphics::CGDisplayVendorNumber;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::cell::Cell;

/// Every screen that somebody can see, by macOS' number, and where it is. The main one first.
pub(super) fn screens(mtm: MainThreadMarker) -> Vec<(u32, NSRect)> {
    let look = |s: objc2::rc::Retained<NSScreen>| (s.CGDirectDisplayID(), s.frame());
    // When none is left macOS makes one up, by "unkn".
    let seen = |s: &(u32, NSRect)| CGDisplayVendorNumber(s.0) != u32::from_be_bytes(*b"unkn");
    let all = NSScreen::screens(mtm).into_iter();
    all.map(look).filter(seen).collect()
}

/// Keeps the window as large as its screen. Nobody else can: it has no edge to pull.
pub(super) struct Fit {
    display: Cell<Option<u32>>,
    /// The screen's frame and the window's at the last look.
    seen: Cell<Option<(NSRect, NSRect)>>,
    /// The screen that went away under the window, and when.
    gone: Cell<Option<(u32, f64)>>,
}
/// A television may drop out for a moment while it connects. Back within these seconds, it has the window again.
const FLICKER: f64 = 10.;

impl Fit {
    pub fn new(display: Option<u32>) -> Self {
        Self {
            display: Cell::new(display),
            seen: Cell::default(),
            gone: Cell::default(),
        }
    }
    pub fn display(&self) -> Option<u32> {
        self.display.get()
    }
    pub fn set_display(&self, display: u32) {
        self.display.set(Some(display));
        self.gone.set(None);
    }

    /// The whole of its screen, or of the main one if that has gone.
    pub fn frame(&self, screens: &[(u32, NSRect)]) -> NSRect {
        let its = screens.iter().find(|s| Some(s.0) == self.display());
        let usual = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1920., 1080.));
        its.or(screens.first()).map_or(usual, |s| s.1)
    }

    /// The frame the window needs now. `on`: where macOS says most of it is. It is asked for only after something
    /// changed: macOS may not give it exactly, and would be asked again at every look.
    pub fn next(
        &self,
        screens: &[(u32, NSRect)],
        on: Option<u32>,
        window: NSRect,
        time: f64,
    ) -> Option<NSRect> {
        // While none is on there is nothing to fit.
        let main = screens.first()?.0;
        let there = |id: &u32| screens.iter().any(|s| s.0 == *id);
        let old = self.display();
        let mut display = on.filter(there).or(old.filter(there)).unwrap_or(main);
        if let Some(old) = old.filter(|id| !there(id)) {
            self.gone.set(Some((old, time)));
        } else if let Some((gone, at)) = self.gone.get() {
            // Not if a player has moved it on meanwhile.
            let stayed = old == Some(display);
            if there(&gone) || !stayed || time - at > FLICKER {
                self.gone.set(None);
            }
            if there(&gone) && stayed && time - at <= FLICKER {
                display = gone;
            }
        }
        self.display.set(Some(display));
        let screen = self.frame(screens);
        let now = Some((screen, window));
        (self.seen.replace(now) != now && window != screen).then_some(screen)
    }

    /// To the next screen, from left to right and round again.
    pub fn go_on(&self, screens: &[(u32, NSRect)]) {
        let mut all: Vec<_> = screens.iter().collect();
        all.sort_by(|a, b| {
            let (a, b) = (a.1.origin, b.1.origin);
            a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
        });
        let here = all.iter().position(|s| Some(s.0) == self.display());
        let next = here.map_or(0, |i| (i + 1) % all.len());
        if let Some(screen) = all.get(next) {
            self.set_display(screen.0);
        }
    }
}

/// No display is switched here: these are sizes a MacBook and a TV have.
#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }
    const MAC: u32 = 1;
    const TV: u32 = 4;
    /// Each as the main screen, and the MacBook's beside the TV.
    const MACBOOK: (u32, NSRect) = (MAC, at(0., 0., 1512., 982.));
    const TELEVISION: (u32, NSRect) = (TV, at(0., 0., 1920., 1080.));
    const BESIDE: (u32, NSRect) = (MAC, at(-1512., 0., 1512., 982.));

    #[test]
    fn the_app_opens_where_it_was_told_to() {
        let tv = (TV, at(1512., 0., 1920., 1080.));
        // The menu bar is on the Mac's own screen.
        assert_eq!(Fit::new(Some(TV)).frame(&[MACBOOK, tv]), tv.1);
        assert_eq!(Fit::new(Some(TV)).frame(&[MACBOOK]), MACBOOK.1);
        assert_eq!(Fit::new(None).frame(&[MACBOOK, tv]), MACBOOK.1);
        assert_eq!(Fit::new(None).frame(&[]).size, NSSize::new(1920., 1080.));
    }

    #[test]
    fn nothing_brings_the_window_back_from_where_a_player_put_it() {
        let both = [TELEVISION, BESIDE];
        let fit = Fit::new(Some(TV));
        assert_eq!(fit.next(&both, Some(TV), TELEVISION.1, 0.), None);
        // Magnet puts half a window on the other screen. It fills that one, and stays.
        let half = at(-1512., 0., 756., 982.);
        assert_eq!(fit.next(&both, Some(MAC), half, 0.), Some(BESIDE.1));
        assert_eq!(fit.next(&both, Some(MAC), BESIDE.1, 0.), None);
        // The next match goes there too, and the lobby comes back there.
        assert_eq!(fit.display(), Some(MAC));
        assert_eq!(fit.frame(&both), BESIDE.1);
    }

    #[test]
    fn a_display_that_comes_changes_nothing_and_one_that_goes_is_replaced() {
        let fit = Fit::new(Some(MAC));
        assert_eq!(fit.next(&[MACBOOK], Some(MAC), MACBOOK.1, 0.), None);
        // A TV comes and is the main screen now. The MacBook's is beside it, with the window on it.
        assert_eq!(
            fit.next(&[TELEVISION, BESIDE], Some(MAC), BESIDE.1, 0.),
            None
        );
        fit.set_display(TV);
        assert_eq!(
            fit.next(&[TELEVISION, BESIDE], Some(TV), TELEVISION.1, 0.),
            None
        );
        // It is gone again, and macOS has pushed the window onto the MacBook's screen, too large for it.
        let pushed = at(0., -98., 1920., 1080.);
        assert_eq!(fit.next(&[MACBOOK], Some(MAC), pushed, 0.), Some(MACBOOK.1));
        // Or it is nowhere, and for a moment there is no screen at all.
        let fit = Fit::new(Some(TV));
        assert_eq!(fit.next(&[], None, TELEVISION.1, 0.), None);
        assert_eq!(
            fit.next(&[MACBOOK], None, TELEVISION.1, 0.),
            Some(MACBOOK.1)
        );
        // Where macOS keeps it a little smaller, it is not asked for again and again.
        let kept = at(0., 0., 1512., 950.);
        let asked = (0..100).filter(|_| fit.next(&[MACBOOK], Some(MAC), kept, 0.).is_some());
        assert_eq!(asked.count(), 1);
    }

    #[test]
    fn the_key_goes_from_screen_to_screen() {
        let third = (9, at(1920., 0., 2560., 1440.));
        let all = [TELEVISION, third, BESIDE];
        let fit = Fit::new(Some(TV));
        let mut seen = vec![];
        for _ in 0..4 {
            fit.go_on(&all);
            seen.extend(fit.display());
        }
        assert_eq!(seen, [9, MAC, TV, 9]);
        fit.go_on(&[MACBOOK]);
        fit.go_on(&[]);
        assert_eq!(fit.display(), Some(MAC));
    }

    #[test]
    fn a_tv_that_drops_out_while_it_connects_gets_the_window_back() {
        let (tv, both) = (TELEVISION.1, [TELEVISION, BESIDE]);
        let start = || {
            let fit = Fit::new(Some(TV));
            assert_eq!(fit.next(&both, Some(TV), tv, 0.), None);
            assert_eq!(fit.next(&[MACBOOK], Some(MAC), tv, 1.), Some(MACBOOK.1));
            assert_eq!(fit.next(&[MACBOOK], Some(MAC), MACBOOK.1, 1.1), None);
            fit
        };
        let fit = start();
        assert_eq!(fit.next(&both, Some(MAC), BESIDE.1, 4.), Some(tv));
        assert_eq!(fit.next(&both, Some(TV), tv, 4.1), None);
        // A player's move is the last word.
        assert_eq!(fit.next(&both, Some(MAC), BESIDE.1, 5.), None);
        assert_eq!(fit.display(), Some(MAC));
        // It was unplugged, and comes back later.
        let fit = start();
        assert_eq!(fit.next(&[MACBOOK], Some(MAC), MACBOOK.1, 30.), None);
        assert_eq!(fit.next(&both, Some(MAC), BESIDE.1, 31.), None);
        assert_eq!(fit.display(), Some(MAC));
    }
}
