//! The game's window. Main thread only. The steps and waits are those of Step 0's 30 live runs.
use crate::{Mode, now};
use hn_abi::{HostError, HostResult};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayCopyAllDisplayModes, CGDisplayCopyDisplayMode, CGDisplayIsBuiltin,
    CGDisplayMode, kCGDisplayShowDuplicateLowResolutionModes,
};
use objc2_foundation::*;
use objc2_quartz_core::{CAMetalLayer, kCAGravityResizeAspect};

/// A screen and how it is set now.
pub struct Screen {
    screen: Retained<NSScreen>,
    /// What to draw, in real dots: all of a built-in panel, also when macOS is set to a scaled size on it, and never more
    /// than any screen has.
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    /// What macOS is set to, in its own dots. A window over the whole screen has this many.
    pub set: (u32, u32),
    /// Name, size and rate in words.
    pub about: String,
}

/// What [`choose`] looks at: width and height in real dots, and refreshes a second.
type Size = (u32, u32, f64);

/// The first screen of exactly the size and rate asked for; without one, the one with the most dots at that rate.
fn choose(screens: &[Size], (width, height, hz): Size) -> Option<usize> {
    let runs = |s: &Size| (s.2 - hz).abs() < 1.0;
    let exact = |s: &Size| (s.0, s.1) == (width, height) && runs(s);
    screens.iter().position(exact).or_else(|| {
        let fit = screens.iter().enumerate().filter(|(_, s)| runs(s));
        // Of two alike the first, which macOS lists as the main one.
        fit.rev()
            .max_by_key(|(_, s)| u64::from(s.0) * u64::from(s.1))
            .map(|(i, _)| i)
    })
}

fn dots(mode: Option<&CGDisplayMode>) -> (u32, u32) {
    (
        CGDisplayMode::pixel_width(mode) as u32,
        CGDisplayMode::pixel_height(mode) as u32,
    )
}

/// A setting that a screen offers: its size as programs see it, its real dots, and whether it is the panel's own.
#[derive(Clone, Copy)]
struct Offered {
    seen: (u32, u32),
    dots: (u32, u32),
    native: bool,
}

/// What to draw on a screen that is `set` to so many dots.
///
/// A built-in panel gets all of its own dots, whatever it is set to. Another screen gets the dots of its setting, but
/// **never more than it has**: set to "looks like 2560 x 1440", a 4K screen has 5120 x 2880 here, 78% more than it can
/// show, because macOS draws the desktop at that size and shrinks it.
fn size_to_draw(built_in: bool, set: (u32, u32), offered: &[Offered]) -> (u32, u32) {
    let area = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    let largest = |fits: &dyn Fn(&Offered) -> bool| {
        let sizes = offered.iter().filter(|m| fits(m)).map(|m| m.dots);
        sizes.max_by_key(|&dots| area(dots))
    };
    let panel = largest(&|m| m.native);
    if built_in {
        return panel.unwrap_or(set);
    }
    let panel = panel.or_else(|| {
        // The screen does not say what its own setting is. Only a scaled setting can have too many dots; then 4K, which
        // the games are made for, if the screen has it in this shape.
        let scaled = offered.iter().any(|m| m.dots == set && m.seen != set);
        let same_shape = |(w, h): (u32, u32)| w.abs_diff(h * set.0 / set.1) <= 1;
        let fits = |m: &Offered| m.seen == m.dots && m.dots.0 <= 3840 && same_shape(m.dots);
        scaled.then(|| largest(&fits)).flatten()
    });
    panel
        .filter(|&panel| area(panel) < area(set))
        .unwrap_or(set)
}

/// Every setting of a screen, also the scaled ones.
fn offered(display: CGDirectDisplayID) -> Vec<Offered> {
    /// `kDisplayModeNativeFlag` of IOKit's `IOGraphicsTypes.h`
    const NATIVE: u32 = 0x0200_0000;
    // SAFETY: a constant of macOS.
    let scaled_too = unsafe { kCGDisplayShowDuplicateLowResolutionModes };
    let options = CFDictionary::from_slices(&[scaled_too], &[CFBoolean::new(true)]);
    // SAFETY: the option is a string with a truth value, as macOS documents it.
    let modes = unsafe { CGDisplayCopyAllDisplayModes(display, Some(options.as_opaque())) };
    let Some(modes) = modes else { return vec![] };
    // SAFETY: macOS documents it as a list of `CGDisplayMode`.
    let modes = unsafe { modes.cast_unchecked::<CGDisplayMode>() };
    let look = |m: CFRetained<CGDisplayMode>| Offered {
        seen: (
            CGDisplayMode::width(Some(&m)) as u32,
            CGDisplayMode::height(Some(&m)) as u32,
        ),
        dots: dots(Some(&m)),
        native: CGDisplayMode::io_flags(Some(&m)) & NATIVE != 0,
    };
    modes.iter().map(look).collect()
}

impl Screen {
    /// Every screen that is on, the main one first.
    fn all(mtm: MainThreadMarker) -> Vec<Self> {
        let look = |screen: Retained<NSScreen>| {
            let display = screen.CGDirectDisplayID();
            let mode = CGDisplayCopyDisplayMode(display);
            let mode = mode.as_deref();
            let set = dots(mode);
            let (width, height) = size_to_draw(CGDisplayIsBuiltin(display), set, &offered(display));
            let hz = CGDisplayMode::refresh_rate(mode);
            let about = format!(
                "{} {width}x{height} at {hz} Hz, macOS set to {}x{}{}, refresh interval {:.4} to {:.4} ms",
                screen.localizedName(),
                set.0,
                set.1,
                // Then macOS has to scale every picture, instead of showing it as it is.
                if set == (width, height) {
                    ""
                } else {
                    " (scaled)"
                },
                screen.minimumRefreshInterval() * 1e3,
                screen.maximumRefreshInterval() * 1e3
            );
            Self {
                screen,
                width,
                height,
                hz,
                set,
                about,
            }
        };
        NSScreen::screens(mtm).into_iter().map(look).collect()
    }

    /// The screen of this size and rate. Without one, the biggest screen of this rate: draw at *its* `width` and
    /// `height`, or the picture is stretched. Never changes a screen's settings. If none has the rate, the error lists
    /// what there is.
    pub fn find(mtm: MainThreadMarker, width: u32, height: u32, hz: f64) -> HostResult<Self> {
        let mut all = Self::all(mtm);
        let sizes: Vec<Size> = all.iter().map(|s| (s.width, s.height, s.hz)).collect();
        if let Some(i) = choose(&sizes, (width, height, hz)) {
            return Ok(all.swap_remove(i));
        }
        let there: Vec<_> = all.into_iter().map(|s| s.about).collect();
        let there = match there.is_empty() {
            true => "none at all".into(),
            false => there.join("; "),
        };
        Err(HostError(format!(
            "no screen runs at {hz} Hz; there is {there}"
        )))
    }

    /// As [`find`](Self::find), but another size than the one asked for is an error.
    pub fn exact(mtm: MainThreadMarker, width: u32, height: u32, hz: f64) -> HostResult<Self> {
        let screen = Self::find(mtm, width, height, hz)?;
        if (screen.width, screen.height) == (width, height) {
            return Ok(screen);
        }
        Err(HostError(format!(
            "no screen runs at {width} x {height} and {hz} Hz; there is {}",
            screen.about
        )))
    }

    /// The kind of window that covers every dot. A Space leaves out the strip beside a MacBook's camera, whatever frame
    /// the window asks for. Only for measuring: a borderless window lies above the players' menu, too.
    pub fn covering(&self, mode: Mode) -> Mode {
        match self.screen.safeAreaInsets().top > 0.0 {
            true => Mode::BorderlessDirect,
            false => mode,
        }
    }

    /// The main screen, whatever its size and rate.
    pub fn main(mtm: MainThreadMarker) -> HostResult<Self> {
        let first = Self::all(mtm).into_iter().next();
        first.ok_or_else(|| HostError("this Mac has no screen that is on".into()))
    }
}

define_class!(
    // SAFETY: NSWindow may be subclassed. Its delegate methods run on the main thread.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[ivars = std::cell::Cell<bool>]
    struct FrontWindow;
    unsafe impl NSObjectProtocol for FrontWindow {}
    unsafe impl NSWindowDelegate for FrontWindow {
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn entered(&self, _: &NSNotification) {self.ivars().set(true);}
        #[unsafe(method(windowDidExitFullScreen:))]
        fn exited(&self, _: &NSNotification) { self.ivars().set(false); }
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn visibility(&self, _: &NSNotification) {
            if let Some(layer) = self.contentView().and_then(|v| v.layer()) {
                layer.setHidden(!self.occlusionState().contains(NSWindowOcclusionState::Visible));
            }
        }
    }
    impl FrontWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            true
        }
    }
);

/// Runs AppKit's own event loop for a while, asking `go_on` at least every 50 ms. `false` ends it early and is returned.
pub fn pump(app: &NSApplication, seconds: f64, mut go_on: impl FnMut() -> bool) -> bool {
    let end = now() + seconds;
    while now() < end {
        objc2::rc::autoreleasepool(|_| {
            let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&NSDate::dateWithTimeIntervalSinceNow(0.05)),
                // SAFETY: the mode is the system's own constant.
                unsafe { NSDefaultRunLoopMode },
                true,
            );
            if let Some(event) = event {
                app.sendEvent(&event);
            }
        });
        if !go_on() {
            return false;
        }
    }
    true
}

/// A full-screen window with the presenter's layer in it. Dropping it gives the screen back.
pub struct GameWindow {
    app: Retained<NSApplication>,
    window: Retained<FrontWindow>,
    view: Retained<NSView>,
    space: bool,
    cursor_hidden: bool,
    closed: bool,
}

impl GameWindow {
    /// Opens the window and waits up to 2.8 seconds for the slide into its Space to finish. `go_on` is asked all the while;
    /// when it says `false` the window goes away again and this is an error.
    pub fn open(
        screen: &Screen,
        layer: &CAMetalLayer,
        mode: Mode,
        title: &str,
        mut go_on: impl FnMut() -> bool,
    ) -> HostResult<Self> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| HostError("the window must be opened on the main thread".into()))?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.finishLaunching();
        let frame = screen.screen.frame();
        let visible = screen.screen.visibleFrame();
        let style = if mode.space() {
            NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable | NSWindowStyleMask::Closable
        } else {
            NSWindowStyleMask::Borderless
        };
        let target = if mode.space() { visible } else { frame };
        // `initWithContentRect:...screen:` interprets the origin relative to `screen`.
        let local = NSRect::new(
            NSPoint::new(
                target.origin.x - frame.origin.x,
                target.origin.y - frame.origin.y,
            ),
            target.size,
        );
        let this = FrontWindow::alloc(mtm).set_ivars(std::cell::Cell::new(false));
        // SAFETY: the normal window initialiser with valid values and a live `NSScreen`.
        let window: Retained<FrontWindow> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: local,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
                screen: Some(&*screen.screen)
            ]
        };
        // SAFETY: we keep the window ourselves.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));
        window.setBackgroundColor(Some(&NSColor::blackColor()));
        layer.setContentsScale(screen.screen.backingScaleFactor());
        let picture = layer.drawableSize();
        let shape = |s: NSSize| s.width / s.height;
        // A picture of another shape keeps it, with black beside it. One made for this screen fills it to the edge.
        if (shape(picture) / shape(frame.size) - 1.0).abs() > 0.01 {
            // SAFETY: the system's own constant.
            layer.setContentsGravity(unsafe { kCAGravityResizeAspect });
        }
        let view =
            NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, frame.size));
        view.setLayer(Some(layer));
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        window.setDelegate(Some(ProtocolObject::from_ref(&*window)));
        let mut this = Self {
            app,
            window,
            view,
            space: mode.space(),
            cursor_hidden: false,
            closed: false,
        };
        if this.space {
            this.window
                .setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
            this.window.setFrame_display(visible, true);
        } else {
            this.window.setLevel(NSMainMenuWindowLevel + 2);
            this.window.setFrame_display(frame, true);
        }
        this.window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        this.app.activateIgnoringOtherApps(true);
        if this.space {
            let mut stay = pump(&this.app, 0.3, &mut go_on);
            if stay {
                this.window.toggleFullScreen(None);
                // Nothing is drawn or timed before the slide is over.
                pump(&this.app, 2.5, || {
                    stay = go_on();
                    stay && !this.window.ivars().get()
                });
            }
            // Dropping `this` closes the window.
            if !stay {
                return Err(HostError("stopped while the window was opening".into()));
            }
            if !this.is_full_screen() {
                return Err(HostError(
                    "macOS did not make the window full screen".into(),
                ));
            }
        }
        NSCursor::hide();
        this.cursor_hidden = true;
        Ok(this)
    }

    /// Handles events for a while; see [`pump`].
    pub fn run(&self, seconds: f64, go_on: impl FnMut() -> bool) -> bool {
        pump(&self.app, seconds, go_on)
    }
    pub fn is_visible(&self) -> bool {
        self.window
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible)
    }
    pub fn is_active(&self) -> bool {
        self.app.isActive()
    }
    pub fn is_opaque(&self) -> bool {
        self.window.isOpaque()
    }
    /// The view's size in real dots.
    pub fn pixels(&self) -> (u32, u32) {
        let size = self.view.convertRectToBacking(self.view.bounds()).size;
        (size.width.round() as u32, size.height.round() as u32)
    }
    fn is_full_screen(&self) -> bool {
        self.window
            .styleMask()
            .contains(NSWindowStyleMask::FullScreen)
    }

    /// Gives the screen back. Takes up to 2 seconds in a Space, for the slide.
    pub fn close(mut self) {
        self.shut();
    }
    fn shut(&mut self) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        if self.cursor_hidden {
            NSCursor::unhide();
        }
        if self.space && self.is_full_screen() {
            self.window.toggleFullScreen(None);
            pump(&self.app, 1.5, || self.window.ivars().get());
        }
        self.window.setDelegate(None);
        self.window.orderOut(None);
        self.window.close();
        pump(&self.app, 0.2, || true);
    }
}

impl Drop for GameWindow {
    fn drop(&mut self) {
        self.shut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UHD: (u32, u32) = (3840, 2160);
    const fn scaled(w: u32, h: u32) -> Offered {
        Offered {
            seen: (w, h),
            dots: (w * 2, h * 2),
            native: false,
        }
    }
    const fn plain(w: u32, h: u32, native: bool) -> Offered {
        Offered {
            seen: (w, h),
            dots: (w, h),
            native,
        }
    }
    /// A 4K screen's settings, as macOS makes them up. `native`: whether it says which one is its own.
    fn dell(native: bool) -> Vec<Offered> {
        vec![
            plain(1920, 1080, false),
            plain(2560, 1440, false),
            plain(3008, 1692, false),
            plain(3840, 2160, native),
            // Every dot of a scaled setting shown as it is: more than the screen has, too.
            plain(5120, 2880, false),
            plain(3840, 1600, false),
            scaled(1280, 720),
            scaled(1504, 846),
            Offered {
                native,
                ..scaled(1920, 1080)
            },
            scaled(2560, 1440),
            scaled(3008, 1692),
            scaled(3360, 1890),
        ]
    }

    #[test]
    fn a_scaled_4k_screen_never_draws_more_than_4k() {
        for says in [true, false] {
            let all = dell(says);
            for set in [(5120, 2880), (6016, 3384), (6720, 3780)] {
                assert_eq!(size_to_draw(false, set, &all), UHD, "{set:?} {says}");
            }
            // "Looks like 1920 x 1080" and no scaling at all are dot for dot.
            assert_eq!(size_to_draw(false, UHD, &all), UHD);
            // Set to less, macOS has no more to show.
            for set in [(3008, 1692), (2560, 1440), (1920, 1080)] {
                assert_eq!(size_to_draw(false, set, &all), set, "{says}");
            }
        }
        // And then it is the one that is chosen, also beside the MacBook's own.
        let (w, h) = size_to_draw(false, (5120, 2880), &dell(true));
        assert_eq!(choose(&[MACBOOK, (w, h, 120.0)], ASKED), Some(1));
    }
    #[test]
    fn larger_screens_keep_their_dots() {
        let studio = [
            plain(5120, 2880, true),
            scaled(2560, 1440),
            scaled(3200, 1800),
        ];
        assert_eq!(size_to_draw(false, (5120, 2880), &studio), (5120, 2880));
        assert_eq!(size_to_draw(false, (6400, 3600), &studio), (5120, 2880));
        // One that does not say, set to all of its dots.
        let wide = [plain(5120, 1440, false), plain(3840, 1080, false)];
        assert_eq!(size_to_draw(false, (5120, 1440), &wide), (5120, 1440));
        assert_eq!(size_to_draw(false, UHD, &[]), UHD);
    }
    #[test]
    fn a_built_in_panel_always_draws_all_of_itself() {
        let panel = [
            plain(2624, 1696, false),
            plain(3456, 2234, true),
            scaled(2056, 1329),
            scaled(1312, 848),
        ];
        for set in [(2624, 1696), (3456, 2234), (4112, 2658)] {
            assert_eq!(size_to_draw(true, set, &panel), (3456, 2234));
        }
        assert_eq!(size_to_draw(true, (2624, 1696), &[]), (2624, 1696));
    }
    /// Asks macOS about the screens that are really there. None at all is fine.
    #[test]
    fn no_real_screen_draws_more_than_its_own_dots() {
        let main = objc2_core_graphics::CGMainDisplayID();
        let set = dots(CGDisplayCopyDisplayMode(main).as_deref());
        let all = offered(main);
        let (w, h) = size_to_draw(CGDisplayIsBuiltin(main), set, &all);
        if let Some(own) = all.iter().find(|m| m.native) {
            assert!(
                w <= own.dots.0 && h <= own.dots.1,
                "{w}x{h} of {:?}",
                own.dots
            );
        }
    }

    const ASKED: Size = (3840, 2160, 120.0);
    const MACBOOK: Size = (3456, 2234, 120.0);

    #[test]
    fn the_4k_screen_comes_first_wherever_it_is_listed() {
        assert_eq!(choose(&[MACBOOK, ASKED], ASKED), Some(1));
        assert_eq!(choose(&[ASKED, MACBOOK], ASKED), Some(0));
        // Also before one with more dots.
        assert_eq!(choose(&[(5120, 2880, 120.0), ASKED], ASKED), Some(1));
    }
    #[test]
    fn without_it_the_biggest_screen_of_the_same_rate() {
        assert_eq!(choose(&[MACBOOK], ASKED), Some(0));
        assert_eq!(choose(&[(3840, 2160, 60.0), MACBOOK], ASKED), Some(1));
        assert_eq!(choose(&[(1920, 1080, 119.88), MACBOOK], ASKED), Some(1));
        assert_eq!(choose(&[MACBOOK, MACBOOK], ASKED), Some(0));
    }
    #[test]
    fn a_slower_screen_never_passes_for_a_fast_one() {
        for hz in [0.0, 60.0, 100.0, 144.0, f64::NAN] {
            assert_eq!(choose(&[(3840, 2160, hz), (3456, 2234, hz)], ASKED), None);
        }
        assert_eq!(choose(&[], ASKED), None);
    }
}
