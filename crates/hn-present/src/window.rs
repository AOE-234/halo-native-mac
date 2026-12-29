//! The game's window. Main thread only. It comes over the lobby's ([`Mode::Over`]), or, for measuring,
//! covers everything.
use crate::{
    Mode,
    keeper::{
        Change, Cover, Front, Keeper, Rise, Rising, below_the_camera, is_question, next_screen,
    },
    now,
    screen::Screen,
    screens::visible,
};
use hn_abi::{HostError, HostResult};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::{CAMetalLayer, kCAGravityResize, kCAGravityResizeAspect};
use std::cell::{Cell, RefCell};

/// A picture of another shape than `room` keeps its own, with black beside it. One made for this screen fills it to the
/// edge.
fn keep_shape(layer: &CAMetalLayer, room: NSSize) {
    let shape = |s: NSSize| s.width / s.height;
    let other = (shape(layer.drawableSize()) / shape(room) - 1.0).abs() > 0.01;
    // SAFETY: the system's own constants.
    let gravity = unsafe {
        match other {
            true => kCAGravityResizeAspect,
            false => kCAGravityResize,
        }
    };
    layer.setContentsGravity(gravity);
}

/// What a window knows about itself.
#[derive(Default)]
struct Its {
    /// The view with the game's picture, where that is not all of the window.
    stage: RefCell<Option<Retained<NSView>>>,
}

define_class!(
    // SAFETY: NSWindow may be subclassed. Its delegate methods run on the main thread.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Its]
    struct FrontWindow;
    unsafe impl NSObjectProtocol for FrontWindow {}
    unsafe impl NSWindowDelegate for FrontWindow {
        /// Another screen, after a cable came out, or no longer the whole one. The size of the picture stays as it is.
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &NSNotification) {
            self.arrange();
            let Some(view) = self.stage() else { return };
            if let Some(Ok(layer)) = view.layer().map(|l| l.downcast::<CAMetalLayer>()) {
                keep_shape(&layer, view.bounds().size);
            }
            // The players' menu lies over it as a window of its own.
            for page in self.childWindows().iter().flatten() {
                page.setFrame_display(self.frame(), true);
            }
        }
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn visibility(&self, _: &NSNotification) {
            if let Some(layer) = self.stage().and_then(|v| v.layer()) {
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

impl FrontWindow {
    fn stage(&self) -> Option<Retained<NSView>> {
        let its = self.ivars().stage.borrow().clone();
        its.or_else(|| self.contentView())
    }
    /// The picture stays below a MacBook's camera.
    fn arrange(&self) {
        let stage = self.ivars().stage.borrow().clone();
        if let (Some(stage), Some(screen)) = (stage, self.screen()) {
            let strip = screen.safeAreaInsets().top;
            stage.setFrame(below_the_camera(self.frame().size, strip));
        }
    }
}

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

/// `lobby`: the program that has started this one, if it is an app. Without one there is nobody who could have left it.
fn in_front(lobby: Option<i32>) -> Front {
    let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return Front::Halo;
    };
    let bundle = front.bundleIdentifier();
    if bundle.is_some_and(|b| is_question(&b.to_string())) {
        return Front::Question;
    }
    let its = front.processIdentifier();
    match lobby {
        Some(lobby) if its != lobby && its != std::process::id() as i32 => Front::Other,
        _ => Front::Halo,
    }
}
fn lobby() -> Option<i32> {
    let parent = std::os::unix::process::parent_id() as i32;
    NSRunningApplication::runningApplicationWithProcessIdentifier(parent).map(|_| parent)
}

/// A window over a whole screen with the presenter's layer in it. Dropping it gives the screen back.
pub struct GameWindow {
    app: Retained<NSApplication>,
    window: Retained<FrontWindow>,
    view: Retained<NSView>,
    cursor_hidden: bool,
    closed: Cell<bool>,
    /// Its way to the front, in [`Mode::Over`].
    rise: Option<RefCell<Rise>>,
    lobby: Option<i32>,
    cover: RefCell<Cover>,
}

impl GameWindow {
    /// Opens the window. It is there at once: macOS slides nowhere, and nothing is waited for.
    pub fn open(
        screen: &Screen,
        layer: &CAMetalLayer,
        mode: Mode,
        title: &str,
    ) -> HostResult<Self> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| HostError("the window must be opened on the main thread".into()))?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.finishLaunching();
        if mode.over() {
            return Ok(Self::over_the_lobby(app, screen, layer, title, mtm));
        }
        let frame = screen.screen.frame();
        // `initWithContentRect:...screen:` interprets the origin relative to `screen`.
        let local = NSRect::new(NSPoint::ZERO, frame.size);
        let this = FrontWindow::alloc(mtm).set_ivars(Its::default());
        // SAFETY: the normal window initialiser with valid values and a live `NSScreen`.
        let window: Retained<FrontWindow> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: local,
                styleMask: NSWindowStyleMask::Borderless,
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
        keep_shape(layer, frame.size);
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
            cursor_hidden: false,
            closed: Cell::new(false),
            rise: None,
            lobby: None,
            cover: RefCell::default(),
        };
        this.window.setLevel(NSMainMenuWindowLevel + 2);
        this.window.setFrame_display(frame, true);
        this.window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        this.app.activateIgnoringOtherApps(true);
        NSCursor::hide();
        this.cursor_hidden = true;
        Ok(this)
    }

    /// A window over the whole screen, on the desktop where the lobby's lies. Nothing moves, and nothing is waited for.
    /// Until [`unveil`](Self::unveil) it can be seen through: the lobby's loading page is there, and then the game.
    ///
    /// It lies on the ordinary level, like the lobby's. So whatever app the players go to comes over it by itself. The Dock
    /// and the menu bar stay away while this program is in front.
    fn make_over(
        app: Retained<NSApplication>,
        screen: &Screen,
        layer: &CAMetalLayer,
        title: &str,
        lobby: Option<i32>,
        mtm: MainThreadMarker,
    ) -> Self {
        let frame = screen.screen.frame();
        let this = FrontWindow::alloc(mtm).set_ivars(Its::default());
        // SAFETY: the normal window initialiser with valid values.
        let window: Retained<FrontWindow> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: frame,
                styleMask: NSWindowStyleMask::Borderless,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        // SAFETY: we keep the window ourselves.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));
        // Without a lobby there is nothing to be seen through it.
        window.setOpaque(lobby.is_none());
        let behind = match lobby {
            Some(_) => NSColor::clearColor(),
            None => NSColor::blackColor(),
        };
        window.setBackgroundColor(Some(&behind));
        window.setHasShadow(false);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        // Said out loud, it keeps clicks from falling through where nothing is drawn yet: they would bring the lobby back.
        window.setIgnoresMouseEvents(false);
        layer.setContentsScale(screen.screen.backingScaleFactor());
        let strip = screen.screen.safeAreaInsets().top;
        let picture = below_the_camera(frame.size, strip);
        keep_shape(layer, picture.size);
        let all = NSRect::new(NSPoint::ZERO, frame.size);
        let room = NSView::initWithFrame(NSView::alloc(mtm), all);
        let view = NSView::initWithFrame(NSView::alloc(mtm), picture);
        view.setLayer(Some(layer));
        view.setWantsLayer(true);
        room.addSubview(&view);
        window.setContentView(Some(&room));
        *window.ivars().stage.borrow_mut() = Some(view.clone());
        window.setDelegate(Some(ProtocolObject::from_ref(&*window)));
        window.setFrame_display(frame, true);
        Self {
            app,
            window,
            view,
            cursor_hidden: false,
            closed: Cell::new(false),
            rise: Some(RefCell::default()),
            lobby,
            cover: RefCell::default(),
        }
    }
    /// Makes the window of [`Mode::Over`] and looks at it, but never shows it. For checks: says what is wrong.
    pub fn check_unseen(screen: &Screen, layer: &CAMetalLayer) -> HostResult<()> {
        let mtm = MainThreadMarker::new().ok_or_else(|| HostError("not the main thread".into()))?;
        let app = NSApplication::sharedApplication(mtm);
        for lobby in [Some(1), None] {
            let this = Self::make_over(app.clone(), screen, layer, "unseen", lobby, mtm);
            let frame = screen.screen.frame();
            let strip = screen.screen.safeAreaInsets().top;
            let picture = below_the_camera(frame.size, strip);
            let veiled = !this.window.isOpaque();
            this.unveil();
            let facts = [
                ("shown", !this.window.isVisible()),
                ("not as large as the screen", this.window.frame() == frame),
                (
                    "not on the ordinary level",
                    this.window.level() == NSNormalWindowLevel,
                ),
                ("the picture lies elsewhere", this.view.frame() == picture),
                (
                    "another layer",
                    this.view
                        .layer()
                        .is_some_and(|l| std::ptr::eq(&*l, &**layer)),
                ),
                ("not to be seen through", veiled == lobby.is_some()),
                ("still to be seen through", this.window.isOpaque()),
                ("it cannot have the keys", this.window.canBecomeKeyWindow()),
            ];
            let wrong: Vec<_> = facts
                .iter()
                .filter(|(_, fine)| !fine)
                .map(|f| f.0)
                .collect();
            if !wrong.is_empty() {
                return Err(HostError(wrong.join(", ")));
            }
        }
        Ok(())
    }
    fn over_the_lobby(
        app: Retained<NSApplication>,
        screen: &Screen,
        layer: &CAMetalLayer,
        title: &str,
        mtm: MainThreadMarker,
    ) -> Self {
        let mut this = Self::make_over(app, screen, layer, title, lobby(), mtm);
        this.app.setPresentationOptions(
            NSApplicationPresentationOptions::HideDock
                | NSApplicationPresentationOptions::HideMenuBar,
        );
        if in_front(this.lobby) == Front::Other {
            this.window.orderBack(None);
        } else {
            // Of all windows, although this program is not in front yet. The lobby's page can be seen through it.
            this.window.orderFrontRegardless();
        }
        this.rise();
        NSCursor::hide();
        this.cursor_hidden = true;
        this
    }
    /// For every turn until [`has_risen`](Self::has_risen): it comes to the front, unless somebody has left Halo.
    pub fn rise(&self) {
        let Some(rise) = self.rise.as_ref().filter(|r| !r.borrow().is_over()) else {
            return;
        };
        let front = in_front(self.lobby);
        let what = rise.borrow_mut().look(self.app.isActive(), front, now());
        match what {
            Rising::Wait | Rising::Behind => {}
            Rising::Ask => {
                self.window.makeKeyAndOrderFront(None);
                #[allow(deprecated)]
                self.app.activateIgnoringOtherApps(true);
            }
            Rising::There => {
                if !self.window.isKeyWindow() && self.window.childWindows().is_none() {
                    self.window.makeKeyAndOrderFront(None);
                }
                // The pointer belongs to the app in front, and this one was not when it hid it.
                if self.cursor_hidden {
                    NSCursor::unhide();
                    NSCursor::hide();
                }
            }
        }
    }
    /// It is in front, or stays behind another app.
    pub fn has_risen(&self) -> bool {
        self.rise.as_ref().is_none_or(|r| r.borrow().is_over())
    }
    /// The game has a picture on the screen. From here on nothing can be seen through the window.
    pub fn unveil(&self) {
        if self.rise.is_some() && !self.window.isOpaque() {
            self.window.setBackgroundColor(Some(&NSColor::blackColor()));
            self.window.setOpaque(true);
        }
        // The lobby may have come over it once more, for somebody who opened Halo a second time.
        if let Some(rise) = &self.rise
            && !self.app.isActive()
        {
            rise.take();
        }
    }
    /// The lobby's page is under it, and is seen until [`unveil`](Self::unveil).
    pub fn is_over_the_lobby(&self) -> bool {
        self.rise.is_some() && self.lobby.is_some()
    }
    /// The players want it on the next screen.
    pub fn go_on(&self) {
        let all = NSScreen::screens(self.window.mtm()).into_iter();
        let all: Vec<_> = all.map(|s| (s.CGDirectDisplayID(), s.frame())).collect();
        let on = self.window.screen().map(|s| s.CGDirectDisplayID());
        if let Some(frame) = next_screen(&all, on) {
            self.window.setFrame_display(frame, true);
        }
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
    /// Looks where the window is and whether that screen is still there. Fills the one that is left when macOS did not.
    pub fn mind(&self, keeper: &mut Keeper) -> Option<Change> {
        let mtm = self.window.mtm();
        let on = self.window.screen();
        if self.rise.is_some()
            && let Some(screen) = &on
            && (self.cover.borrow_mut()).is_due(screen.frame(), self.window.frame())
        {
            self.window.setFrame_display(screen.frame(), true);
        }
        let id = on.as_ref().map(|s| s.CGDirectDisplayID());
        let whole = on.is_some_and(|s| s.frame() == self.window.frame());
        let change = keeper.look(&visible(mtm), id, whole, self.app.isActive(), now());
        if let Some(Change::Fill(id)) = change {
            let mut all = NSScreen::screens(mtm).into_iter();
            if let Some(screen) = all.find(|s| s.CGDirectDisplayID() == id) {
                self.window.setFrame_display(screen.frame(), true);
            }
        }
        change
    }
    /// Takes the window away at once, while another app is in front. It is never closed twice.
    pub fn vanish(&self) {
        if self.closed.replace(true) {
            return;
        }
        if self.cursor_hidden {
            NSCursor::unhide();
        }
        self.window.setDelegate(None);
        if let Some(layer) = self.view.layer() {
            layer.setHidden(true);
        }
        self.window.close();
    }
    /// Gives the screen back.
    pub fn close(mut self) {
        self.shut();
    }
    fn shut(&mut self) {
        if self.closed.replace(true) {
            return;
        }
        if self.cursor_hidden {
            NSCursor::unhide();
        }
        self.window.setDelegate(None);
        self.window.orderOut(None);
        self.window.close();
        if self.rise.is_none() {
            pump(&self.app, 0.2, || true);
        }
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

    #[test]
    fn the_picture_keeps_its_shape_on_every_screen() {
        // Apple's names for the two rules.
        let rule = |width, height| {
            let layer = CAMetalLayer::new();
            layer.setDrawableSize(NSSize::new(3840., 2160.));
            // The 4K screen it was made for, and then the one it has now.
            keep_shape(&layer, NSSize::new(1920., 1080.));
            assert_eq!(layer.contentsGravity().to_string(), "resize");
            keep_shape(&layer, NSSize::new(width, height));
            layer.contentsGravity().to_string()
        };
        // A MacBook's, below its camera, and a window over half of the screen.
        assert_eq!(rule(1312., 822.), "resizeAspect");
        assert_eq!(rule(960., 1050.), "resizeAspect");
        // Another television.
        assert_eq!(rule(3840., 2160.), "resize");
    }
}
