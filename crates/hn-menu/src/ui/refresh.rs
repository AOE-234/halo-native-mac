//! Observe the physical display even when there is no window.
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::NSScreen;
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_foundation::{NSDefaultRunLoopMode, NSObject, NSObjectProtocol, NSRunLoop};
use objc2_quartz_core::{CACurrentMediaTime, CADisplayLink, CAFrameRateRange};
use std::cell::Cell;

#[derive(Copy, Clone, Default, Debug)]
pub struct Tick {
    pub count: u64,
    pub start: f64,
    pub target: f64,
    pub received: f64,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=Cell<Tick>]
    struct HaloRefresh;
    unsafe impl NSObjectProtocol for HaloRefresh {}
    impl HaloRefresh {
        #[unsafe(method(refresh:))]
        fn refresh(&self, link:&CADisplayLink){
            self.ivars().set(Tick {
                count: self.ivars().get().count + 1,
                start: link.timestamp(),
                target: link.targetTimestamp(),
                received: CACurrentMediaTime(),
            });
        }
    }
);
pub struct Clock {
    source: Retained<HaloRefresh>,
    link: Retained<CADisplayLink>,
}
impl Clock {
    pub fn new(screen: &NSScreen, mtm: MainThreadMarker) -> Self {
        let source = HaloRefresh::alloc(mtm).set_ivars(Cell::default());
        let hz = screen.maximumFramesPerSecond().clamp(60, 120) as f32;
        // SAFETY: the selector is defined above; both the link and the
        // receiver live on the main thread, until invalidate.
        unsafe {
            let source: Retained<HaloRefresh> = msg_send![super(source), init];
            let link = screen.displayLinkWithTarget_selector(&source, sel!(refresh:));
            link.setPreferredFrameRateRange(CAFrameRateRange::new(hz, hz, hz));
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSDefaultRunLoopMode);
            Self { source, link }
        }
    }
    pub fn tick(&self) -> Tick {
        self.source.ivars().get()
    }
    pub fn pump(&self, seconds: f64) {
        // SAFETY: Core Foundation owns this constant.
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, seconds, true);
    }
}
impl Drop for Clock {
    fn drop(&mut self) {
        self.link.invalidate()
    }
}

/// A single display link on the main run loop. The callback records time only:
/// event handling, input and drawing always remain outside AppKit callbacks.
#[derive(Default)]
pub struct Pacer {
    source: Option<(u32, isize, Clock)>,
    consumed: u64,
    silent: bool,
}
impl Pacer {
    /// Only the UI thread requests interactive scheduling. Helpers keep their
    /// own priority. A system that declines the hint still uses the same link.
    pub fn interactive(_: MainThreadMarker) -> Self {
        // SAFETY: public constant, valid relative priority, current thread only.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
        }
        Self::default()
    }
    /// The time used by display timestamps, in seconds since boot.
    pub fn now() -> f64 {
        CACurrentMediaTime()
    }
    pub fn wait(
        &mut self,
        screen: Option<&NSScreen>,
        mtm: MainThreadMarker,
        turn: f64,
        period: f64,
    ) -> Option<Tick> {
        let Some(screen) = screen else {
            self.source = None;
            self.silent = true;
            let left = turn + period - Self::now();
            if left > 0. {
                std::thread::park_timeout(std::time::Duration::from_secs_f64(left));
            }
            return None;
        };
        let key = (screen.CGDirectDisplayID(), screen.maximumFramesPerSecond());
        if self
            .source
            .as_ref()
            .is_none_or(|(id, hz, _)| (*id, *hz) != key)
        {
            self.source = Some((key.0, key.1, Clock::new(screen, mtm)));
            self.consumed = 0;
            self.silent = false;
        }
        let link = &self.source.as_ref()?.2;
        let refresh = 1. / key.1.clamp(60, 120) as f64;
        let limit = turn + if self.silent { refresh } else { refresh * 1.55 };
        loop {
            let now = Self::now();
            let tick = link.tick();
            if tick.count != self.consumed {
                self.consumed = tick.count;
                // A timeout may already have started work for this refresh.
                if tick.target > now && !(self.silent && tick.start <= turn) {
                    self.silent = false;
                    return Some(tick);
                }
            }
            if now >= limit {
                self.silent = true;
                return None;
            }
            link.pump(limit - now);
        }
    }
}
