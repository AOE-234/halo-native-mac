//! The macOS window, after Halo Couch's `app/src/window.rs`. It covers one screen, as a couch needs it, and the
//! match goes to the same one.
//! AppKit is driven only by the main thread. Callbacks queue events; [`Window::tick`] hands them to the [`Desk`] and asks
//! for a redraw when something changed.
use super::{
    Artwork, Board, Rect,
    arrival::{Arrival, Step},
    fit::{Fit, screens},
};
use crate::{Desk, Device, Outcome, Zone};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSDate, NSDefaultRunLoopMode, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};
use objc2_quartz_core::CALayer;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

mod stage;
pub use stage::{Stage as Presentation, Surface};

enum Event {
    Press(Zone),
    Hover(Option<Zone>),
    Scroll(isize),
    Key(u16, bool, String),
    Close,
}
type Queue = Rc<RefCell<Vec<Event>>>;

pub struct Scene {
    desk: Rc<RefCell<Desk>>,
    art: RefCell<Artwork>,
    stage: RefCell<Option<Presentation>>,
    managed: Cell<bool>,
    board: RefCell<Board>,
    events: Queue,
    scroll: Cell<f64>,
    /// The gold frame on its way from what was selected to what is.
    glide: RefCell<Glide>,
}
#[derive(Default)]
struct Glide {
    to: Option<(Zone, Rect)>,
    from: Option<Rect>,
    since: f64,
    /// The last picture has it, so one more is needed without it.
    painted: bool,
}
/// How long it takes, in seconds.
const GLIDE: f64 = 0.14;

fn ns(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.width, r.height))
}

define_class!(
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind=MainThreadOnly]
    #[ivars=(Zone, Queue)]
    struct HaloButton;
    unsafe impl NSObjectProtocol for HaloButton {}
    impl HaloButton {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let (zone, events) = self.ivars();
            events.borrow_mut().push(Event::Press(*zone));
            true
        }
    }
);

define_class!(
    /// The view that paints the menu and hears the mouse and keyboard.
    #[unsafe(super(NSView))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Scene]
    pub struct View;
    unsafe impl NSObjectProtocol for View {}
    impl View {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let scene = self.ivars();
            if scene.managed.get(){return;}
            let size = self.bounds().size;
            // A callback must not panic, so a busy value is skipped. The next redraw paints it.
            let (Ok(desk), Ok(mut art)) = (scene.desk.try_borrow(), scene.art.try_borrow_mut())
            else {
                return;
            };
            let board = desk.draw(&mut art, size.width, size.height);
            if let Ok(mut glide) = scene.glide.try_borrow_mut() {
                if self.layer().is_some() { glide.track(&board,desk.now()); } else { glide.paint(&board, desk.now()); }
            }
            scene.board.replace(board);
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(zone) = self.zone(event) {
                self.push(Event::Press(zone))
            }
        }
        #[unsafe(method(mouseMoved:))]
        fn moved(&self, event: &NSEvent) {
            let zone = self.zone(event);
            if zone.is_some() {
                NSCursor::pointingHandCursor().set()
            } else {
                NSCursor::arrowCursor().set()
            }
            self.push(Event::Hover(zone));
        }
        #[unsafe(method(mouseExited:))]
        fn exited(&self, _event: &NSEvent) {
            NSCursor::arrowCursor().set();
            self.push(Event::Hover(None));
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let flags = event.modifierFlags();
            if flags.intersects(
                NSEventModifierFlags::Command
                    | NSEventModifierFlags::Control
                    | NSEventModifierFlags::Option,
            ) {
                // SAFETY: NSView's own method with its own argument.
                unsafe {
                    let _: () = msg_send![super(self), keyDown: event];
                }
                return;
            }
            let key = event.keyCode();
            if event.isARepeat() && !(123..=126).contains(&key) {
                return;
            }
            let text = event
                .charactersIgnoringModifiers()
                .map(|s| s.to_string().to_lowercase())
                .unwrap_or_default();
            let shift = flags.contains(NSEventModifierFlags::Shift);
            self.push(Event::Key(key, shift, text));
        }
        #[unsafe(method(scrollWheel:))]
        fn scrolling(&self, event: &NSEvent) {
            let amount = event.scrollingDeltaY();
            let last = &self.ivars().scroll;
            if !event.momentumPhase().is_empty()
                || amount.abs() <= 0.4
                || event.timestamp() - last.get() <= 0.078
            {
                return;
            }
            last.set(event.timestamp());
            self.push(Event::Scroll(if amount > 0.0 { -1 } else { 1 }));
        }
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility(&self) -> Option<Retained<NSArray>> {
            Some(self.elements())
        }
    }
);

impl Glide {
    fn part(&self, now: f64) -> Option<f64> {
        let part = (now - self.since) / GLIDE;
        (self.from.is_some() && part < 1.).then_some(part.max(0.))
    }
    fn at(&self, now: f64) -> Option<Rect> {
        let (from, (_, to)) = (self.from?, self.to?);
        // Fast at first, then slower.
        let part = 1. - (1. - self.part(now)?).powi(3);
        let mix = |a: f64, b: f64| a + (b - a) * part;
        Some(Rect::new(
            mix(from.x, to.x),
            mix(from.y, to.y),
            mix(from.width, to.width),
            mix(from.height, to.height),
        ))
    }
    fn track(&mut self, board: &Board, now: f64) {
        let gold = board.gold;
        let place = |zone| board.hits.iter().find(|h| h.zone == zone).map(|h| h.bounds);
        let next = gold.and_then(|zone| Some((zone, place(zone)?)));
        if next.map(|n| n.0) != self.to.map(|t| t.0) {
            self.from = self.at(now).or(self.to.map(|(_, rect)| rect));
            self.since = now;
        }
        self.to = next;
    }
    fn paint(&mut self, board: &Board, now: f64) {
        self.track(board, now);
        let rect = self.at(now);
        self.painted = rect.is_some();
        if let Some(rect) = rect {
            super::native::frame(rect.inset(-6.));
        }
    }
    /// What has to be painted again while it moves, and once more when it has arrived.
    #[cfg(test)]
    fn area(&self, now: f64) -> Option<Rect> {
        if self.part(now).is_none() && !self.painted {
            return None;
        }
        let (a, (_, b)) = (self.from?, self.to?);
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        let (right, low) = (a.max_x().max(b.max_x()), a.max_y().max(b.max_y()));
        Some(Rect::new(x, y, right - x, low - y).inset(-12.))
    }
}

/// These two solids move independently of the lettering and images behind them.
#[derive(Default)]
struct Accents {
    focus: Option<Retained<CALayer>>,
    bar: Option<Retained<CALayer>>,
}
impl Accents {
    fn place(
        slot: &mut Option<Retained<CALayer>>,
        parent: &CALayer,
        rect: Option<Rect>,
        border: bool,
    ) {
        let Some(r) = rect else {
            if let Some(layer) = slot.take() {
                layer.removeFromSuperlayer()
            }
            return;
        };
        let layer = slot.get_or_insert_with(|| {
            let layer = CALayer::layer();
            let gold = super::native::GOLD.native().CGColor();
            if border {
                layer.setBorderColor(Some(&gold));
                layer.setBorderWidth(3.);
                layer.setCornerRadius(10.);
            } else {
                layer.setBackgroundColor(Some(&gold));
            }
            layer.setZPosition(2.);
            parent.addSublayer(&layer);
            layer
        });
        layer.setFrame(ns(r));
    }
    fn clear(&mut self) {
        for layer in [self.focus.take(), self.bar.take()].into_iter().flatten() {
            layer.removeFromSuperlayer();
        }
    }
}

impl View {
    /// A view that paints `desk`. It needs no window: a test can have it paint into a bitmap.
    pub fn new(desk: Rc<RefCell<Desk>>, art: Artwork, mtm: MainThreadMarker) -> Retained<Self> {
        let alloc = Self::alloc(mtm).set_ivars(Scene {
            desk,
            art: RefCell::new(art),
            stage: Default::default(),
            managed: Cell::new(false),
            board: RefCell::default(),
            events: Queue::default(),
            scroll: Cell::new(0.),
            glide: RefCell::default(),
        });
        let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1536., 900.));
        // SAFETY: NSView's designated initialiser.
        let view: Retained<Self> = unsafe { msg_send![super(alloc), initWithFrame: bounds] };
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let tracked = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner is the view, which outlives its own tracking area.
        unsafe {
            view.setAccessibilityRole(Some(NSAccessibilityGroupRole));
            view.setAccessibilityLabel(Some(&NSString::from_str("Halo")));
            let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                bounds,
                tracked,
                Some(&view),
                None,
            );
            view.addTrackingArea(&area);
        }
        view
    }

    /// What was painted last.
    pub fn board(&self) -> Board {
        self.ivars().board.borrow().clone()
    }

    /// Hands what the mouse, keyboard and screen reader did to the desk.
    pub fn deliver(&self) {
        let events = std::mem::take(&mut *self.ivars().events.borrow_mut());
        let mut desk = self.ivars().desk.borrow_mut();
        let mut stale = self
            .ivars()
            .stage
            .borrow()
            .as_ref()
            .is_some_and(Presentation::pending);
        for event in events {
            if stale && matches!(event, Event::Press(_) | Event::Hover(_)) {
                continue;
            }
            stale |= matches!(event, Event::Press(_) | Event::Key(..) | Event::Scroll(_));
            match event {
                Event::Press(zone) => desk.press(zone),
                Event::Hover(zone) => desk.hover(zone),
                Event::Scroll(lines) => desk.scroll(lines),
                Event::Key(key, shift, text) => desk.key(key, shift, &text),
                Event::Close => desk.quit(),
            }
        }
    }

    fn push(&self, event: Event) {
        self.ivars().events.borrow_mut().push(event)
    }

    fn zone(&self, event: &NSEvent) -> Option<Zone> {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        self.ivars().board.borrow().hit(point.x, point.y)
    }

    fn elements(&self) -> Retained<NSArray> {
        let window = self.window();
        let frame = |r| {
            let inside = self.convertRect_toView(ns(r), None);
            window
                .as_ref()
                .map_or(inside, |w| w.convertRectToScreen(inside))
        };
        let board = self.ivars().board.borrow();
        let mut items =
            Vec::<Retained<AnyObject>>::with_capacity(board.reading.len() + board.hits.len());
        // SAFETY: AppKit's own accessibility setters, with the types they name.
        unsafe {
            for (bounds, content) in &board.reading {
                let text = NSAccessibilityElement::new();
                text.setAccessibilityParent(Some(self));
                text.setAccessibilityRole(Some(NSAccessibilityStaticTextRole));
                text.setAccessibilityValue(Some(&NSString::from_str(content)));
                text.setAccessibilityFrame(frame(*bounds));
                items.push(Retained::into_super(Retained::into_super(text)));
            }
            for hit in &board.hits {
                let alloc = HaloButton::alloc(self.mtm())
                    .set_ivars((hit.zone, self.ivars().events.clone()));
                let button: Retained<HaloButton> = msg_send![super(alloc), init];
                button.setAccessibilityParent(Some(self));
                button.setAccessibilityRole(Some(NSAccessibilityButtonRole));
                button.setAccessibilityLabel(Some(&NSString::from_str(&hit.label)));
                button.setAccessibilityFrame(frame(hit.bounds));
                items.push(Retained::into_super(Retained::into_super(
                    Retained::into_super(button),
                )));
            }
        }
        NSArray::from_retained_slice(&items)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Queue]
    struct HaloDelegate;
    unsafe impl NSObjectProtocol for HaloDelegate {}
    unsafe impl NSWindowDelegate for HaloDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn close_requested(&self, _window: &NSWindow) -> bool {
            self.ivars().borrow_mut().push(Event::Close);
            false
        }
    }
);

/// The lobby's window. The app owns the loop: each tick, read the controllers and the report lines, then call
/// [`Self::tick`].
pub struct Window {
    pub desk: Rc<RefCell<Desk>>,
    window: Retained<NSWindow>,
    view: Retained<View>,
    fit: Fit,
    arrival: RefCell<Arrival>,
    _delegate: Retained<HaloDelegate>,
    submitted: Cell<bool>,
}

define_class!(
    // SAFETY: NSWindow may be subclassed; only two getters are changed.
    #[unsafe(super(NSWindow))]
    #[thread_kind=MainThreadOnly]
    struct CouchWindow;
    impl CouchWindow {
        // A window without a frame gets no keys unless it says so.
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

impl Window {
    /// Makes the window without showing it.
    pub fn new(desk: Desk, art: Artwork, display: Option<u32>, mtm: MainThreadMarker) -> Self {
        let fit = Fit::new(display);
        let frame = fit.frame(&screens(mtm));
        let alloc = CouchWindow::alloc(mtm).set_ivars(());
        // SAFETY: NSWindow's designated initialiser.
        let window: Retained<CouchWindow> = unsafe {
            msg_send![super(alloc), initWithContentRect: frame,
                styleMask: NSWindowStyleMask::Borderless,
                backing: NSBackingStoreType::Buffered, defer: false]
        };
        let window = Retained::into_super(window);
        window.setTitle(&NSString::from_str("Halo"));
        window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            3. / 255.,
            17. / 255.,
            30. / 255.,
            1.,
        )));
        window.setAcceptsMouseMovedEvents(true);
        // SAFETY: we keep the only strong reference, and AppKit's own constant.
        unsafe {
            window.setReleasedWhenClosed(false);
            let _: () = msg_send![&*window, setRestorable: false];
            if let Some(dark) = NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) {
                window.setAppearance(Some(&dark));
            }
        }
        let mut desk = desk;
        desk.background_work();
        let desk = Rc::new(RefCell::new(desk));
        let view = View::new(desk.clone(), art, mtm);
        view.ivars().managed.set(true);
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        window.setFrame_display(frame, false);
        let alloc = HaloDelegate::alloc(mtm).set_ivars(view.ivars().events.clone());
        // SAFETY: NSObject's initialiser.
        let delegate: Retained<HaloDelegate> = unsafe { msg_send![super(alloc), init] };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Self {
            desk,
            window,
            view,
            fit,
            arrival: RefCell::default(),
            _delegate: delegate,
            submitted: Cell::new(false),
        }
    }

    /// Shows the window and takes the keyboard.
    pub fn show(&self) {
        self.make_ready();
        self.take_the_front();
    }
    /// After a match: on top of all others at once, and to the front with the next [`Self::tick`]. See [`Arrival`].
    pub fn show_after_match(&self) {
        self.make_ready();
        self.window.setLevel(NSFloatingWindowLevel);
        self.window.orderFrontRegardless();
        self.window.displayIfNeeded();
        self.arrival.borrow_mut().begin();
    }
    fn take_the_front(&self) {
        self.window.makeKeyAndOrderFront(None);
        self.window.makeFirstResponder(Some(&self.view));
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.window.mtm()).activateIgnoringOtherApps(true);
    }
    /// Shows it behind everything else, and takes nothing: another game is in front.
    pub fn show_behind(&self) {
        self.make_ready();
        self.window.orderBack(None);
    }
    fn make_ready(&self) {
        let app = NSApplication::sharedApplication(self.window.mtm());
        self.settle();
        // The screen may have gone or changed meanwhile.
        let frame = self.fit.frame(&screens(self.window.mtm()));
        self.window.setFrame_display(frame, false);
        // Only while Halo is in front: whoever goes to another app finds their Mac as they know it.
        app.setPresentationOptions(
            NSApplicationPresentationOptions::AutoHideDock
                | NSApplicationPresentationOptions::AutoHideMenuBar,
        );
        self.view.setNeedsDisplay(true);
    }

    fn settle(&self) {
        self.arrival.borrow_mut().end();
        self.make_ordinary();
    }
    /// A match's window can come over it from here on. It may still be on its way to the front.
    pub fn make_ordinary(&self) {
        // A window that enters a level lies on top of it, so only once.
        if self.window.level() != NSNormalWindowLevel {
            self.window.setLevel(NSNormalWindowLevel);
        }
    }

    /// Out of the way while a match runs.
    pub fn hide(&self) {
        if let Some(mut stage) = self.view.ivars().stage.take() {
            stage.clear();
        }
        self.view.ivars().board.replace(Board::default());
        let mut art = self.view.ivars().art.borrow_mut();
        art.layered = false;
        art.release();
        drop(art);
        self.settle();
        self.window.orderOut(None);
        let app = NSApplication::sharedApplication(self.window.mtm());
        app.setPresentationOptions(NSApplicationPresentationOptions::Default);
    }

    /// CPU drawing or a layer update requested this turn. Not proof of scanout.
    pub fn flush_submission(&self) -> bool {
        // The recorder samples the clock after this call, including the
        // main-thread handover that an implicit transaction defers.
        objc2::rc::autoreleasepool(|_| objc2_quartz_core::CATransaction::flush());
        self.submitted.take()
    }

    /// Let the actual window choose the display, including after a move.
    pub fn refresh_screen(&self) -> Option<Retained<NSScreen>> {
        self.window
            .isVisible()
            .then(|| self.window.screen())
            .flatten()
    }

    /// The screen it is on, or comes back to after a match.
    pub fn display(&self) -> Option<u32> {
        self.fit.display()
    }
    /// The match has moved. The window comes back there.
    pub fn come_back_on(&self, display: u32) {
        self.fit.set_display(display);
    }
    /// It opened a moment ago, and its real screen has only now come. Nothing is brought to the front.
    pub fn put_on(&self, display: u32) {
        self.fit.set_display(display);
        let frame = self.fit.frame(&screens(self.window.mtm()));
        self.window.setFrame_display(frame, false);
        self.view.setNeedsDisplay(true);
    }
    /// The player wants it on the next screen.
    pub fn go_on(&self) {
        self.fit.go_on(&screens(self.window.mtm()));
        self.show();
    }

    /// Runs AppKit's waiting events, then the desk. `lines` come from the preparing process.
    pub fn tick(&self, devices: &[Device], lines: &[String], now: f64) -> Vec<Outcome> {
        let app = NSApplication::sharedApplication(self.window.mtm());
        // SAFETY: AppKit's constant run loop mode.
        unsafe {
            while let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&NSDate::distantPast()),
                NSDefaultRunLoopMode,
                true,
            ) {
                app.sendEvent(&event);
            }
        }
        let step = self.arrival.borrow_mut().look(app.isActive(), now);
        match step {
            Some(Step::TakeTheFront) => self.take_the_front(),
            Some(Step::Settle) => self.settle(),
            None => {}
        }
        {
            let mut desk = self.desk.borrow_mut();
            desk.pads(devices, now);
            for line in lines {
                if let Err(e) = desk.line(line, now) {
                    eprintln!("menu: {e}");
                }
            }
        }
        let external = self
            .view
            .ivars()
            .events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Key(..) | Event::Press(_) | Event::Scroll(_)));
        self.view.deliver();
        if self.window.isVisible()
            && let on = self.window.screen().map(|s| s.CGDirectDisplayID())
            && let Some(frame) =
                self.fit
                    .next(&screens(self.window.mtm()), on, self.window.frame(), now)
        {
            self.window.setFrame_display(frame, false);
            self.view.setNeedsDisplay(true);
        }
        let mut desk = self.desk.borrow_mut();
        let pressed = desk.take_pressed();
        if pressed {
            // It comes back when the mouse is moved.
            NSCursor::setHiddenUntilMouseMoves(true);
        }
        if self.window.isVisible()
            && let Some(parent) = self.view.layer()
        {
            let scene = self.view.ivars();
            let size = self.view.bounds().size;
            let mut slot = scene.stage.borrow_mut();
            let stage = slot.get_or_insert_with(|| Presentation::new(&scene.art.borrow()));
            let surface = Surface {
                width: size.width,
                height: size.height,
                ratio: self.window.backingScaleFactor(),
            };
            let updated = stage.tick(&parent, &mut desk, surface, false, pressed || external);
            self.submitted.set(updated);
            if stage.swapped()
                && let Some(board) = stage.board()
            {
                scene.board.replace(board.clone());
            }
        }
        desk.take_outcomes()
    }
}

#[cfg(test)]
mod tests;
