//! The full-screen run itself. The main thread owns the window; one other thread draws.
use crate::{analyze, gate, render::*};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{
    CGDisplayCopyDisplayMode, CGDisplayMode, CGEventSource, CGEventSourceStateID, CGEventType,
};
use objc2_foundation::*;
use objc2_quartz_core::*;
use std::{cell::Cell, sync::atomic::Ordering::Relaxed, time::Duration};

#[derive(Clone, Debug)]
pub struct Options {
    /// Native full-screen Space (true) or a borderless window over everything (false).
    pub space: bool,
    /// Opaque: macOS may show the picture directly. Not opaque: macOS always composites it.
    pub opaque: bool,
    pub pace: Pace,
    pub drawables: usize,
    /// `CAMetalDisplayLink.preferredFrameLatency`; none keeps the system's own.
    pub latency: Option<f32>,
    pub seconds: f64,
    pub warmup: f64,
    /// 0 = the player gave the go-ahead: no idle check, and only a key press ends the run early.
    pub idle: f64,
    pub out: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    /// `CAMetalDisplayLink` on its own thread.
    Link,
    /// A plain loop held back by `nextDrawable`.
    Next,
    /// The same, with `presentDrawable:afterMinimumDuration:` one refresh.
    Minimum,
    /// The same, with `presentsWithTransaction`.
    Transaction,
}

impl Options {
    pub fn mode(&self) -> String {
        format!(
            "{}-{}-{}-{}{}",
            if self.space { "space" } else { "borderless" },
            if self.opaque { "direct" } else { "composited" },
            format!("{:?}", self.pace).to_lowercase(),
            self.drawables,
            self.latency
                .map(|l| format!("-latency{l}"))
                .unwrap_or_default()
        )
    }
}

struct LinkState {
    renderer: Renderer,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and the class has no Drop.
    #[unsafe(super(NSObject))]
    #[ivars = LinkState]
    struct LinkDelegate;

    unsafe impl NSObjectProtocol for LinkDelegate {}

    unsafe impl CAMetalDisplayLinkDelegate for LinkDelegate {
        #[unsafe(method(metalDisplayLink:needsUpdate:))]
        fn needs_update(&self, _link: &CAMetalDisplayLink, u: &CAMetalDisplayLinkUpdate) {
            let wake = now();
            let r = &self.ivars().renderer;
            r.frame(
                &u.drawable(),
                Present::Plain,
                wake,
                Some((u.targetTimestamp(), u.targetPresentationTimestamp())),
                0.0,
            );
        }
    }
);

struct SendLayer(Retained<CAMetalLayer>);
// SAFETY: CAMetalLayer lets one other thread take drawables; the main thread leaves its settings alone meanwhile.
unsafe impl Send for SendLayer {}

pub fn new_layer(r: &Renderer, o: &Options) -> Retained<CAMetalLayer> {
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(&r.device));
    layer.setPixelFormat(FORMAT);
    layer.setFramebufferOnly(true);
    layer.setDrawableSize(CGSize {
        width: WIDTH as f64,
        height: HEIGHT as f64,
    });
    layer.setMaximumDrawableCount(o.drawables);
    layer.setDisplaySyncEnabled(true);
    layer.setPresentsWithTransaction(o.pace == Pace::Transaction);
    layer.setOpaque(o.opaque);
    layer
}

/// Draws until `log.stop`. Returns the link's own latency setting, for the record.
fn draw(r: Renderer, layer: SendLayer, o: &Options, hz: f64) {
    let SendLayer(layer) = layer;
    NSThread::currentThread().setQualityOfService(NSQualityOfService::UserInteractive);
    let log = r.log.clone();
    if o.pace == Pace::Link {
        let this = LinkDelegate::alloc().set_ivars(LinkState { renderer: r });
        // SAFETY: NSObject's init takes nothing.
        let delegate: Retained<LinkDelegate> = unsafe { msg_send![super(this), init] };
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
        link.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let hz = hz as f32;
        link.setPreferredFrameRateRange(CAFrameRateRange {
            minimum: hz,
            maximum: hz,
            preferred: hz,
        });
        if let Some(l) = o.latency {
            link.setPreferredFrameLatency(l);
        }
        println!(
            "display link: preferredFrameLatency {}",
            link.preferredFrameLatency()
        );
        let rl = NSRunLoop::currentRunLoop();
        // SAFETY: the link is added to, and removed from, this thread's own run loop.
        unsafe { link.addToRunLoop_forMode(&rl, NSDefaultRunLoopMode) };
        while !log.stop.load(Relaxed) {
            objc2::rc::autoreleasepool(|_| {
                // SAFETY: the mode is the system's own constant.
                unsafe {
                    rl.runMode_beforeDate(
                        NSDefaultRunLoopMode,
                        &NSDate::dateWithTimeIntervalSinceNow(0.1),
                    )
                };
            });
        }
        link.invalidate();
        return;
    }
    let how = match o.pace {
        Pace::Minimum => Present::Minimum(1.0 / hz),
        Pace::Transaction => Present::Transaction,
        _ => Present::Plain,
    };
    while !log.stop.load(Relaxed) {
        objc2::rc::autoreleasepool(|_| {
            let asked = now();
            match layer.nextDrawable() {
                Some(d) => {
                    let got = now();
                    r.frame(&d, how, got, None, (got - asked) * 1e3);
                }
                None => {
                    log.no_drawable.fetch_add(1, Relaxed);
                }
            }
        });
    }
}

fn screen(mtm: MainThreadMarker) -> Result<(Retained<NSScreen>, f64, String), String> {
    for s in NSScreen::screens(mtm) {
        let id = s.CGDirectDisplayID();
        let mode = CGDisplayCopyDisplayMode(id);
        let (w, h) = (
            CGDisplayMode::pixel_width(mode.as_deref()),
            CGDisplayMode::pixel_height(mode.as_deref()),
        );
        let hz = CGDisplayMode::refresh_rate(mode.as_deref());
        let about = format!(
            "{} {w}x{h} at {hz} Hz, refresh interval {:.4} to {:.4} ms",
            s.localizedName(),
            s.minimumRefreshInterval() * 1e3,
            s.maximumRefreshInterval() * 1e3
        );
        if (w, h) == (WIDTH, HEIGHT) && (hz - 120.0).abs() < 1.0 {
            return Ok((s, hz, about));
        }
        println!("not this screen: {about}");
    }
    Err("no screen is running at 3840 x 2160 and 120 Hz".into())
}

define_class!(
    // SAFETY: NSWindow may be subclassed; only two getters are changed.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    struct FrontWindow;
    impl FrontWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool { true }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool { true }
    }
);

struct Seen {
    ticks: Cell<u32>,
    hidden: Cell<u32>,
    inactive: Cell<u32>,
}

/// Runs AppKit's own event loop for a while. `false` from `each` ends it early.
fn pump(app: &NSApplication, seconds: f64, mut each: impl FnMut() -> bool) -> bool {
    let end = now() + seconds;
    while now() < end {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: the mode is the system's own constant.
            let e = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&NSDate::dateWithTimeIntervalSinceNow(0.05)),
                unsafe { NSDefaultRunLoopMode },
                true,
            );
            if let Some(e) = e {
                app.sendEvent(&e);
            }
        });
        if !each() {
            return false;
        }
    }
    true
}

pub fn run(o: &Options) -> Result<bool, String> {
    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    let (screen, hz, about) = screen(mtm)?;
    let log = Log::new(((o.seconds + o.warmup + 12.0) * hz * 1.5) as usize);
    let renderer = Renderer::new(log.clone())?;
    let layer = new_layer(&renderer, o);
    layer.setContentsScale(screen.backingScaleFactor());

    // Last look before anything appears. This may have waited an hour for the lock.
    gate::check(o.idle)?;
    let began = now();
    let limit = o.seconds + o.warmup + 40.0;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs_f64(limit));
        eprintln!(
            "STOPPED: still running after {limit:.0} s, so the screen is given back by force"
        );
        std::process::exit(5);
    });
    // Any input since the window appeared means the player is back.
    let back = {
        let idle = o.idle;
        move || {
            let key = CGEventSource::seconds_since_last_event_type(
                CGEventSourceStateID::HIDSystemState,
                CGEventType::KeyDown,
            );
            let last = if idle > 0.0 {
                gate::idle_seconds()
            } else {
                key
            };
            last + 0.05 < now() - began
        }
    };

    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.finishLaunching();
    let style = if o.space {
        NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable | NSWindowStyleMask::Closable
    } else {
        NSWindowStyleMask::Borderless
    };
    let this = FrontWindow::alloc(mtm).set_ivars(());
    // SAFETY: the normal window initialiser with valid values.
    let window: Retained<FrontWindow> = unsafe {
        msg_send![super(this), initWithContentRect: screen.frame(), styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
    };
    // SAFETY: we keep the window ourselves.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(ns_string!("Halo Native screen test"));
    window.setBackgroundColor(Some(&NSColor::blackColor()));
    let view = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, screen.frame().size),
    );
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);
    window.setContentView(Some(&view));
    if o.space {
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
    } else {
        window.setLevel(NSMainMenuWindowLevel + 2);
        window.setFrame_display(screen.frame(), true);
    }
    window.makeKeyAndOrderFront(None);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    let mut why: Option<String> = None;
    if o.space {
        pump(&app, 0.3, || true);
        window.toggleFullScreen(None);
        // Let the slide into the new Space finish before anything is drawn or timed.
        if !pump(&app, 2.5, || !back()) {
            why = Some("the player came back".into());
        }
        if !window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            why = Some("macOS did not make the window full screen".into());
        }
    }
    NSCursor::hide();

    let (mut from, mut to) = (0.0, 0.0);
    let seen = Seen {
        ticks: Cell::new(0),
        hidden: Cell::new(0),
        inactive: Cell::new(0),
    };
    if why.is_none() {
        let send = SendLayer(layer.clone());
        let opts = o.clone();
        let thread = std::thread::Builder::new()
            .name("draw".into())
            .spawn(move || draw(renderer, send, &opts, hz))
            .map_err(|e| e.to_string())?;
        from = now() + o.warmup;
        to = from + o.seconds;
        // Draw half a second past the window, so the picture after its end is known too.
        let whole = pump(&app, o.warmup + o.seconds + 0.5, || {
            if now() > from && now() < to {
                seen.ticks.set(seen.ticks.get() + 1);
                seen.hidden.set(
                    seen.hidden.get()
                        + u32::from(
                            !window
                                .occlusionState()
                                .contains(NSWindowOcclusionState::Visible),
                        ),
                );
                seen.inactive
                    .set(seen.inactive.get() + u32::from(!app.isActive()));
            }
            !back()
        });
        if !whole {
            why = Some("the player came back".into());
        }
        log.stop.store(true, Relaxed);
        thread.join().map_err(|_| "the drawing thread crashed")?;
        pump(&app, 0.3, || true); // the last pictures' answers
    }
    let bounds = view.convertRectToBacking(view.bounds()).size;
    let window_opaque = window.isOpaque();
    NSCursor::unhide();
    if o.space && window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        window.toggleFullScreen(None);
        pump(&app, 1.5, || true);
    }
    window.orderOut(None);
    window.close();
    pump(&app, 0.2, || true);

    let count = |a: &std::sync::atomic::AtomicU64| a.load(Relaxed);
    if why.is_none() {
        why = if (bounds.width, bounds.height) != (WIDTH as f64, HEIGHT as f64) {
            Some(format!(
                "the view was {} x {} pixels",
                bounds.width, bounds.height
            ))
        } else if count(&log.wrong_size) + count(&log.gpu_errors) + count(&log.no_drawable) > 0 {
            Some("wrong size, graphics error or no drawable".into())
        } else if seen.hidden.get() > 0 {
            Some("the window was covered".into())
        } else {
            None
        };
    }
    let m = |k: &str, v: String| (k.to_owned(), v);
    let mut meta = vec![
        m("mode", o.mode()),
        m("valid", if why.is_none() { "yes" } else { "no" }.into()),
        m("options", format!("{o:?}")),
        m("screen", about),
        m("hz", hz.to_string()),
        m("system", system()),
        m("began", NSDate::now().description().to_string()),
        m("window_from", format!("{from:.9}")),
        m("window_to", format!("{to:.9}")),
        m("view_pixels", format!("{}x{}", bounds.width, bounds.height)),
        m("layer_opaque", layer.isOpaque().to_string()),
        m("window_opaque", window_opaque.to_string()),
        m(
            "ticks_hidden_inactive",
            format!(
                "{} {} {}",
                seen.ticks.get(),
                seen.hidden.get(),
                seen.inactive.get()
            ),
        ),
        m("wrong_size", count(&log.wrong_size).to_string()),
        m("gpu_errors", count(&log.gpu_errors).to_string()),
        m("no_drawable", count(&log.no_drawable).to_string()),
    ];
    if let Some(w) = &why {
        meta.push(m("why_invalid", w.clone()));
    }
    std::fs::write(&o.out, log.csv(&meta)).map_err(|e| format!("{}: {e}", o.out))?;
    println!("wrote {}", o.out);
    match (&why, analyze::read(std::path::Path::new(&o.out))?.summary()) {
        (None, Ok(s)) => {
            analyze::line(&o.mode(), "this run", &s);
            let faults = s.faults();
            if !faults.is_empty() {
                println!("NOT COUNTED: {}", faults.join("; "));
            }
            Ok(faults.is_empty())
        }
        (None, Err(e)) => {
            println!("NOT COUNTED: {e}");
            Ok(false)
        }
        (Some(w), _) => {
            println!("NOT COUNTED: {w}");
            Ok(false)
        }
    }
}

/// The same drawing and handing over with no window and nothing on the screen, for Metal's own checks.
pub fn headless(frames: u32) -> Result<(), String> {
    let log = Log::new(frames as usize * 4);
    let r = Renderer::new(log.clone())?;
    r.offscreen(frames)?;
    println!(
        "off screen: {frames} frames at {WIDTH} x {HEIGHT}, every one different and its number read back right"
    );
    let mut o = Options {
        space: true,
        opaque: true,
        pace: Pace::Next,
        drawables: 3,
        latency: None,
        seconds: 0.0,
        warmup: 0.0,
        idle: 0.0,
        out: String::new(),
    };
    for (opaque, pace, drawables) in [
        (true, Pace::Next, 3),
        (false, Pace::Next, 2),
        (true, Pace::Minimum, 3),
        (true, Pace::Transaction, 3),
    ] {
        (o.opaque, o.pace, o.drawables) = (opaque, pace, drawables);
        let layer = new_layer(&r, &o);
        let how = match pace {
            Pace::Minimum => Present::Minimum(1.0 / 120.0),
            Pace::Transaction => Present::Transaction,
            _ => Present::Plain,
        };
        let first = log.drawn();
        for _ in 0..frames.min(120) {
            objc2::rc::autoreleasepool(|_| {
                let d = layer.nextDrawable().ok_or("no drawable")?;
                r.frame(&d, how, now(), None, 0.0);
                Ok::<_, String>(())
            })?;
        }
        std::thread::sleep(Duration::from_millis(200));
        let done = log.slots[first..log.drawn()]
            .iter()
            .filter(|s| s.gpu_end.get() > s.gpu_start.get())
            .count();
        println!(
            "unattached layer, {}: {} handed over, {done} finished by the graphics chip",
            o.mode(),
            log.drawn() - first
        );
        if done != log.drawn() - first {
            return Err("some frames never finished".into());
        }
    }
    let bad = log.gpu_errors.load(Relaxed) + log.wrong_size.load(Relaxed);
    if bad > 0 {
        Err(format!("{bad} graphics errors or wrong sizes"))
    } else {
        Ok(())
    }
}

/// Breaks a Metal rule on purpose, to show that the checks are switched on and would be seen.
pub fn provoke() -> Result<(), String> {
    // AGENTS.md: no run that is expected to crash, or to stop on purpose, without asking the player first. Refused unless asked
    // for, and then only with Metal's checks set to report in the log instead of ending the program.
    if std::env::var("HN_ALLOW_PROVOKE").as_deref() != Ok("1") {
        eprintln!(
            "REFUSED: provoke breaks a Metal rule on purpose (AGENTS.md). Only with the player's yes: HN_ALLOW_PROVOKE=1"
        );
        std::process::exit(2);
    }
    // SAFETY: this command has started no other thread yet, and no Metal device, which reads these when it is made.
    unsafe {
        std::env::set_var("MTL_DEBUG_LAYER", "1");
        std::env::set_var("MTL_DEBUG_LAYER_ERROR_MODE", "nslog");
    }
    let r = Renderer::new(Log::new(1))?;
    let o = Options {
        space: true,
        opaque: true,
        pace: Pace::Next,
        drawables: 3,
        latency: None,
        seconds: 0.0,
        warmup: 0.0,
        idle: 0.0,
        out: String::new(),
    };
    let layer = new_layer(&r, &o);
    layer.setPixelFormat(objc2_metal::MTLPixelFormat::RGBA16Float); // the pipeline was built for BGRA8
    let d = layer.nextDrawable().ok_or("no drawable")?;
    r.frame(&d, Present::Plain, now(), None, 0.0);
    std::thread::sleep(Duration::from_millis(200));
    println!("nothing stopped the wrong frame: Metal's checks are OFF");
    Ok(())
}
