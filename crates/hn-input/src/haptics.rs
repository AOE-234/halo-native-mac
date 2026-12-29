//! Two motors per controller, through Core Haptics. Everything happens on a queue of its own, because starting an
//! engine can take many milliseconds and neither the game nor the controllers may wait for it.
//!
//! What Smash Native found out about macOS 27 (`haptics_apple.m`) and is done the same way here:
//! * A hum that is stopped in the middle can leave an Xbox controller's motors running even after the app is gone. So a
//!   rumble is a row of short pulses that end by themselves. Silence is a pulse turned down to nothing.
//! * The engines of an Xbox controller's two handles override each other instead of adding up. It gets one for both. A
//!   DualSense can play them apart.
//! * An engine can stop by itself, and playing on it then raises an exception. The handlers note it, and the note is
//!   looked at before each call. If it stops in the instant between, [`guarded`] ends that one call and not the program.
use crate::{
    MotorSink, Motors, PLAYERS,
    guard::guarded,
    mac::{at_exit, fast_queue},
};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::{
    AnyThread, extern_class, extern_conformance, extern_methods,
    rc::{Allocated, Retained, autoreleasepool},
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSArray, NSError, NSString};
use objc2_game_controller::{
    GCController, GCDevice, GCDeviceHaptics, GCHapticsLocality, GCHapticsLocalityDefault,
    GCHapticsLocalityHandles, GCHapticsLocalityLeftHandle, GCHapticsLocalityRightHandle,
};
use std::{
    ffi::c_float,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

// The few parts of Core Haptics that are needed, from its headers in the macOS 27 SDK.
#[link(name = "CoreHaptics", kind = "framework")]
unsafe extern "C" {
    static CHHapticEventTypeHapticContinuous: &'static NSString;
    static CHHapticEventParameterIDHapticIntensity: &'static NSString;
    static CHHapticDynamicParameterIDHapticIntensityControl: &'static NSString;
}

extern_class!(
    #[unsafe(super(NSObject))]
    struct CHHapticEngine;
);
extern_conformance!(
    unsafe impl NSObjectProtocol for CHHapticEngine {}
);
impl CHHapticEngine {
    extern_methods!(
        #[unsafe(method(setPlaysHapticsOnly:))]
        unsafe fn set_plays_haptics_only(&self, only: bool);
        #[unsafe(method(setAutoShutdownEnabled:))]
        unsafe fn set_auto_shutdown(&self, on: bool);
        #[unsafe(method(setStoppedHandler:))]
        unsafe fn set_stopped_handler(&self, f: &block2::DynBlock<dyn Fn(isize)>);
        #[unsafe(method(setResetHandler:))]
        unsafe fn set_reset_handler(&self, f: &block2::DynBlock<dyn Fn()>);
        #[unsafe(method(currentTime))]
        unsafe fn current_time(&self) -> f64;
        #[unsafe(method(startAndReturnError:_))]
        unsafe fn start(&self) -> Result<(), Retained<NSError>>;
        #[unsafe(method(stopWithCompletionHandler:))]
        unsafe fn stop(&self, done: Option<&block2::DynBlock<dyn Fn(*mut NSError)>>);
        #[unsafe(method(createPlayerWithPattern:error:_))]
        unsafe fn create_player(
            &self,
            pattern: &CHHapticPattern,
        ) -> Result<Retained<ProtocolObject<dyn CHHapticPatternPlayer>>, Retained<NSError>>;
    );
}

objc2::extern_protocol!(
    #[allow(clippy::missing_safety_doc)] // only the framework's own class has it
    unsafe trait CHHapticPatternPlayer: NSObjectProtocol {
        #[unsafe(method(startAtTime:error:_))]
        unsafe fn start_at(&self, time: f64) -> Result<(), Retained<NSError>>;
        #[unsafe(method(sendParameters:atTime:error:_))]
        unsafe fn send(
            &self,
            parameters: &NSArray<CHHapticDynamicParameter>,
            time: f64,
        ) -> Result<(), Retained<NSError>>;
    }
);

extern_class!(
    #[unsafe(super(NSObject))]
    struct CHHapticPattern;
);
impl CHHapticPattern {
    extern_methods!(
        #[unsafe(method(initWithEvents:parameters:error:_))]
        unsafe fn init(
            this: Allocated<Self>,
            events: &NSArray<CHHapticEvent>,
            parameters: &NSArray<CHHapticDynamicParameter>,
        ) -> Result<Retained<Self>, Retained<NSError>>;
    );
}

extern_class!(
    #[unsafe(super(NSObject))]
    struct CHHapticEvent;
);
impl CHHapticEvent {
    extern_methods!(
        #[unsafe(method(initWithEventType:parameters:relativeTime:duration:))]
        unsafe fn init(
            this: Allocated<Self>,
            kind: &NSString,
            parameters: &NSArray<CHHapticEventParameter>,
            time: f64,
            duration: f64,
        ) -> Retained<Self>;
    );
}

extern_class!(
    #[unsafe(super(NSObject))]
    struct CHHapticEventParameter;
);
impl CHHapticEventParameter {
    extern_methods!(
        #[unsafe(method(initWithParameterID:value:))]
        unsafe fn init(this: Allocated<Self>, id: &NSString, value: c_float) -> Retained<Self>;
    );
}

extern_class!(
    #[unsafe(super(NSObject))]
    struct CHHapticDynamicParameter;
);
impl CHHapticDynamicParameter {
    extern_methods!(
        #[unsafe(method(initWithParameterID:value:relativeTime:))]
        unsafe fn init(
            this: Allocated<Self>,
            id: &NSString,
            value: c_float,
            time: f64,
        ) -> Retained<Self>;
    );
}

type Outcome<T> = Result<T, Retained<NSError>>;
type Player = Retained<ProtocolObject<dyn CHHapticPatternPlayer>>;

const PULSE: Duration = Duration::from_millis(500);
/// The next pulse is made this long before the last one ends.
const LEAD: Duration = Duration::from_millis(150);
/// An engine that has nothing to do is stopped after this long, because it costs the controller's battery.
const IDLE: Duration = Duration::from_secs(30);

/// One pulse at full strength, turned down to `value` from its first moment.
fn pulse(value: f32) -> Outcome<Retained<CHHapticPattern>> {
    // SAFETY: the initialisers get what the headers ask for; the names are the framework's own constants.
    unsafe {
        let full = CHHapticEventParameter::init(
            CHHapticEventParameter::alloc(),
            CHHapticEventParameterIDHapticIntensity,
            1.,
        );
        let event = CHHapticEvent::init(
            CHHapticEvent::alloc(),
            CHHapticEventTypeHapticContinuous,
            &NSArray::from_retained_slice(&[full]),
            0.,
            PULSE.as_secs_f64(),
        );
        CHHapticPattern::init(
            CHHapticPattern::alloc(),
            &NSArray::from_retained_slice(&[event]),
            &strength(value),
        )
    }
}

fn strength(value: f32) -> Retained<NSArray<CHHapticDynamicParameter>> {
    // SAFETY: as in `pulse`.
    let parameter = unsafe {
        CHHapticDynamicParameter::init(
            CHHapticDynamicParameter::alloc(),
            CHHapticDynamicParameterIDHapticIntensityControl,
            value,
            0.,
        )
    };
    NSArray::from_retained_slice(&[parameter])
}

/// When the next pulse has to be made, if one has to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Never,
    At(Instant),
}
/// `end`: of the last pulse. `retry`: not before this, after a failure.
fn next_pulse(wanted: f32, end: Option<Instant>, retry: Option<Instant>, now: Instant) -> Next {
    if wanted <= 0. {
        return Next::Never;
    }
    let due = end.map_or(now, |end| end - LEAD);
    Next::At(retry.map_or(due, |at| due.max(at)))
}
/// Seconds without a try after so many failures in a row.
fn pause(failures: u32) -> Duration {
    Duration::from_secs(1 << failures.clamp(1, 4) >> 1)
}

/// Whether to use the whole controller in place of a part of it that does not work. One that has worked gets some more
/// tries: engines stop by themselves at times.
fn give_up(worked: bool, failures: u32) -> bool {
    failures >= if worked { 4 } else { 1 }
}

struct Engine {
    engine: Retained<CHHapticEngine>,
    /// It stopped by itself.
    dead: Arc<AtomicBool>,
    /// The last pulse, and the one before, which still plays until the last one begins.
    players: Vec<Player>,
    end: Option<Instant>,
}
impl Engine {
    fn start(haptics: &GCDeviceHaptics, place: &GCHapticsLocality) -> Option<Self> {
        guarded(|| Self::start_it(haptics, place)).flatten()
    }
    fn start_it(haptics: &GCDeviceHaptics, place: &GCHapticsLocality) -> Option<Self> {
        // The binding for macOS leaves this method out, because it does not know CHHapticEngine.
        // SAFETY: the header's signature: one NSString, and an engine or nil.
        let engine: Option<Retained<CHHapticEngine>> =
            unsafe { objc2::msg_send![haptics, createEngineWithLocality: place] };
        let this = Self {
            engine: engine?,
            dead: Arc::default(),
            players: vec![],
            end: None,
        };
        let (stopped, reset) = (this.dead.clone(), this.dead.clone());
        // SAFETY: plain setters. The handlers may come on any thread, and only set a flag.
        unsafe {
            this.engine.set_plays_haptics_only(true);
            this.engine.set_auto_shutdown(false);
            this.engine
                .set_stopped_handler(&RcBlock::new(move |_| stopped.store(true, SeqCst)));
            this.engine
                .set_reset_handler(&RcBlock::new(move || reset.store(true, SeqCst)));
            this.engine.start().ok()?;
        }
        Some(this)
    }
    fn is_dead(&self) -> bool {
        self.dead.load(SeqCst)
    }
    fn is_playing(&self, now: Instant) -> bool {
        self.end.is_some_and(|end| now < end)
    }
    /// Another pulse, from where the last one ends.
    fn pulse(&mut self, value: f32, now: Instant) -> bool {
        let begin = self.end.map_or(now, |end| end.max(now));
        let Ok(pattern) = pulse(value) else {
            return false;
        };
        if self.is_dead() {
            return false;
        }
        // SAFETY: only this queue uses the engine and its players. If the engine has stopped, `call` notices.
        let player = self.call(|| unsafe {
            let at = self.engine.current_time() + (begin - now).as_secs_f64();
            let player = self.engine.create_player(&pattern).ok()?;
            (!self.is_dead() && player.start_at(at).is_ok()).then_some(player)
        });
        let Some(player) = player.flatten() else {
            return false;
        };
        self.end = Some(begin + PULSE);
        self.players.push(player);
        if self.players.len() > 2 {
            self.players.remove(0);
        }
        true
    }
    fn turn(&self, value: f32, now: Instant) -> bool {
        if !self.is_playing(now) {
            return true;
        }
        let strength = strength(value);
        // SAFETY: as in `pulse`. Time 0 means now.
        let tell = |p: &Player| {
            !self.is_dead() && self.call(|| unsafe { p.send(&strength, 0.) }.is_ok()) == Some(true)
        };
        // Each of them is told, and only the last one's answer counts: the one before has ended most of the time.
        self.players.iter().fold(true, |_, p| tell(p))
    }
    /// A call on the engine or a player. After an exception it counts as stopped.
    fn call<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let result = guarded(f);
        if result.is_none() {
            self.dead.store(true, SeqCst);
        }
        result
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        if !self.is_dead() {
            // SAFETY: no conditions.
            self.call(|| unsafe { self.engine.stop(None) });
        }
    }
}

struct Motor {
    haptics: Retained<GCDeviceHaptics>,
    place: &'static GCHapticsLocality,
    engine: Option<Engine>,
    wanted: f32,
    /// Its engine has started at least once.
    worked: bool,
    failures: u32,
    retry: Option<Instant>,
    /// Since when it has had nothing to do.
    idle: Instant,
    /// Not used any more, for [`Pads::leaving`].
    left: Vec<Engine>,
}
impl Motor {
    fn new(haptics: &Retained<GCDeviceHaptics>, place: &'static GCHapticsLocality) -> Self {
        let now = Instant::now();
        let mut this = Self {
            haptics: haptics.clone(),
            place,
            engine: None,
            wanted: 0.,
            worked: false,
            failures: 0,
            retry: None,
            idle: now,
            left: vec![],
        };
        // Ahead of the first rumble, which would come late otherwise.
        this.start(now);
        // A match that had to stop at once could not turn its motors down. Nothing to hear or feel of this one.
        if let Some(engine) = &mut this.engine {
            engine.pulse(0., now);
        }
        this
    }
    fn start(&mut self, now: Instant) {
        self.engine = Engine::start(&self.haptics, self.place);
        if self.engine.is_some() {
            self.worked = true;
        } else {
            self.failed(now);
        }
    }
    fn failed(&mut self, now: Instant) {
        self.let_go(now);
        self.failures += 1;
        self.retry = Some(now + pause(self.failures));
    }
    /// Its engine plays its last pulse to the end, turned down as far as it still listens.
    fn let_go(&mut self, now: Instant) {
        if let Some(engine) = self.engine.take() {
            engine.turn(0., now);
            self.left.push(engine);
        }
    }
    fn set(&mut self, value: u16, now: Instant) {
        let value = f32::from(value) / 65535.;
        if value == self.wanted {
            return;
        }
        (self.wanted, self.idle) = (value, now);
        if self.engine.as_ref().is_some_and(|e| !e.turn(value, now)) {
            self.failed(now);
        }
    }
    /// Does what is due, and says when to look again.
    fn work(&mut self, now: Instant, keep: bool) -> Option<Instant> {
        if self.engine.as_ref().is_some_and(Engine::is_dead) {
            self.failed(now);
        }
        loop {
            let end = self.engine.as_ref().and_then(|e| e.end);
            match next_pulse(self.wanted, end, self.retry, now) {
                Next::At(at) if at > now => return Some(at),
                Next::At(_) => {
                    if self.engine.is_none() {
                        self.start(now);
                    }
                    if let Some(engine) = &mut self.engine {
                        if engine.pulse(self.wanted, now) {
                            (self.failures, self.retry) = (0, None);
                        } else {
                            self.failed(now);
                        }
                    }
                }
                Next::Never => {
                    let until = self.idle + IDLE;
                    if keep || self.engine.is_none() {
                        return None;
                    }
                    if now < until {
                        return Some(until);
                    }
                    self.engine = None;
                }
            }
        }
    }
}

struct Pad {
    haptics: Retained<GCDeviceHaptics>,
    /// The heavy and the light motor, or one for both.
    motors: Vec<Motor>,
}
impl Pad {
    fn new(controller: &GCController) -> Option<Self> {
        // SAFETY: plain getters; the names are the framework's own constants.
        unsafe {
            let haptics = controller.haptics()?;
            let places = haptics.supportedLocalities();
            let has = |place: &GCHapticsLocality| places.containsObject(place);
            let split = has(GCHapticsLocalityLeftHandle) && has(GCHapticsLocalityRightHandle);
            let mut kind = controller.productCategory().to_string();
            kind.extend(controller.vendorName().map(|n| n.to_string()));
            let motors = if split && kind.contains("DualSense") {
                [GCHapticsLocalityLeftHandle, GCHapticsLocalityRightHandle]
                    .map(|p| Motor::new(&haptics, p))
                    .into()
            } else if has(GCHapticsLocalityHandles) {
                vec![Motor::new(&haptics, GCHapticsLocalityHandles)]
            } else {
                vec![Motor::new(&haptics, GCHapticsLocalityDefault)]
            };
            Some(Self { haptics, motors })
        }
    }
    fn set(&mut self, m: Motors, now: Instant) {
        match &mut self.motors[..] {
            [low, high] => {
                low.set(m.low, now);
                high.set(m.high, now);
            }
            all => all
                .iter_mut()
                .for_each(|motor| motor.set(m.low.max(m.high), now)),
        }
    }
    fn work(&mut self, now: Instant, keep: bool, wanted: Motors) -> Option<Instant> {
        let next = self
            .motors
            .iter_mut()
            .filter_map(|m| m.work(now, keep))
            .min();
        // SAFETY: the framework's own constant.
        let default = unsafe { GCHapticsLocalityDefault };
        if self
            .motors
            .iter()
            .any(|m| give_up(m.worked, m.failures) && !std::ptr::eq(m.place, default))
        {
            // Some name handles that then do not work. One that worked and has now failed four times is treated the same.
            let mut whole = Motor::new(&self.haptics, default);
            for mut motor in std::mem::take(&mut self.motors) {
                motor.let_go(now);
                whole.left.append(&mut motor.left);
            }
            self.motors = vec![whole];
            self.set(wanted, now);
            return Some(now);
        }
        next
    }
}

/// Lets a framework object go to the queue that will use it.
pub(crate) struct Carry<T>(pub Retained<T>);
// SAFETY: GameController's and Core Haptics' objects may be used from any thread; they are not tied to the main one.
// Each place that uses one says which queue or lock keeps two threads from using it together.
unsafe impl<T> Send for Carry<T> {}
impl<T> Carry<T> {
    /// A method, so that a closure takes the whole wrapper with it.
    pub fn get(&self) -> &T {
        &self.0
    }
}

#[derive(Default)]
struct Pads {
    pads: [Option<Pad>; PLAYERS],
    /// Kept, so that a request that comes before its controller's motors are ready is not lost.
    wanted: [Motors; PLAYERS],
    /// Turned down already, but they may not be stopped before their last pulse ends.
    leaving: Vec<Engine>,
    in_match: bool,
    /// The next look that is planned.
    planned: Option<Instant>,
}
// SAFETY: used on the haptics queue only.
unsafe impl Send for Pads {}
impl Pads {
    fn leave(&mut self, player: usize) {
        let now = Instant::now();
        if let Some(pad) = self.pads[player].take() {
            for mut motor in pad.motors {
                motor.let_go(now);
                self.leaving.append(&mut motor.left);
            }
        }
    }
    fn work(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        for (pad, wanted) in self.pads.iter_mut().zip(self.wanted) {
            let Some(pad) = pad else { continue };
            let at = pad.work(now, self.in_match, wanted);
            next = [next, at].into_iter().flatten().min();
            for motor in &mut pad.motors {
                self.leaving.append(&mut motor.left);
            }
        }
        self.leaving.retain(|e| !e.is_dead() && e.is_playing(now));
        let gone = self.leaving.iter().filter_map(|e| e.end).min();
        [next, gone].into_iter().flatten().min()
    }
}

type Shared = Arc<Mutex<Pads>>;
fn lock(pads: &Shared) -> MutexGuard<'_, Pads> {
    pads.lock().unwrap_or_else(PoisonError::into_inner)
}
/// On the queue: does what is due, and comes back when the next thing is.
fn work(queue: &DispatchRetained<DispatchQueue>, pads: &Shared) {
    let mut all = lock(pads);
    let Some(next) = all.work() else { return };
    if all.planned.is_some_and(|at| at <= next) {
        return;
    }
    all.planned = Some(next);
    drop(all);
    let (own, weak) = (queue.clone(), Arc::downgrade(pads));
    let when =
        DispatchTime::NOW.time(next.saturating_duration_since(Instant::now()).as_nanos() as i64);
    // Fails only for a time that cannot be expressed.
    let _ = queue.after(when, move || {
        if let Some(pads) = weak.upgrade() {
            autoreleasepool(|_| {
                {
                    let mut all = lock(&pads);
                    if all.planned == Some(next) {
                        all.planned = None;
                    }
                }
                work(&own, &pads);
            });
        }
    });
}

#[derive(Clone)]
pub(crate) struct Haptics {
    queue: DispatchRetained<DispatchQueue>,
    pads: Shared,
    _quiet: Arc<dyn Fn() + Send + Sync>,
}

impl Haptics {
    pub fn new() -> Self {
        let (queue, pads) = (fast_queue("hn-input.haptics"), Shared::default());
        let (q, p) = (queue.clone(), pads.clone());
        let quiet: Arc<dyn Fn() + Send + Sync> = Arc::new(move || silence(&q, &p));
        at_exit(&quiet);
        Self {
            queue,
            pads,
            _quiet: quiet,
        }
    }
    fn later(&self, f: impl FnOnce(&mut Pads) + Send + 'static) {
        let (queue, pads) = (self.queue.clone(), self.pads.clone());
        self.queue.exec_async(move || {
            autoreleasepool(|_| {
                f(&mut lock(&pads));
                work(&queue, &pads);
            });
        });
    }
    /// The controller whose motors a player has now.
    pub fn seat(&self, player: usize, controller: Option<Carry<GCController>>) {
        self.later(move |all| {
            all.leave(player);
            all.pads[player] = controller.and_then(|c| Pad::new(c.get()));
            if let Some(pad) = &mut all.pads[player] {
                pad.set(all.wanted[player], Instant::now());
            }
        });
    }
    /// Keeps the engines ready while a match is on.
    pub fn set_in_match(&self, on: bool) {
        self.later(move |all| all.in_match = on);
    }
    /// Stops every motor, and returns when that is done: half a second at the most, and at once if nothing rumbled.
    pub fn stop(&self) {
        silence(&self.queue, &self.pads);
    }
}
fn silence(queue: &DispatchQueue, pads: &Shared) {
    let own = pads.clone();
    queue.exec_sync(move || {
        autoreleasepool(|_| {
            let mut all = lock(&own);
            all.wanted = Default::default();
            (0..PLAYERS).for_each(|p| all.leave(p));
        });
    });
    loop {
        let own = pads.clone();
        let (tell, told) = std::sync::mpsc::channel();
        queue.exec_sync(move || {
            let mut all = lock(&own);
            all.work();
            let _ = tell.send(all.leaving.iter().filter_map(|e| e.end).max());
        });
        match told.recv() {
            Ok(Some(end)) => std::thread::sleep(end.saturating_duration_since(Instant::now())),
            _ => return,
        }
    }
}

impl MotorSink for Haptics {
    fn set(&self, player: usize, motors: Motors) {
        self.later(move |all| {
            all.wanted[player] = motors;
            if let Some(pad) = &mut all.pads[player] {
                pad.set(motors, Instant::now());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use block2::DynBlock;
    use objc2::{
        ClassType, DefinedClass, define_class, msg_send,
        runtime::{AnyClass, AnyObject},
        sel,
    };
    use std::sync::atomic::AtomicUsize;

    /// What the motors of a made-up controller were told.
    #[derive(Default)]
    struct Log {
        /// The strength of every pulse, as the framework describes it.
        pulses: Mutex<Vec<String>>,
        /// Which pulse was told another strength, by number.
        turned: Mutex<Vec<usize>>,
        /// These answer that with an error.
        refuse: Mutex<Vec<usize>>,
        stopped: AtomicUsize,
    }
    define_class!(
        // SAFETY: NSObject has no conditions for subclasses, and none of these has a `Drop`.
        #[unsafe(super(NSObject))]
        #[ivars = (usize, Arc<Log>)]
        struct FakePlayer;
        impl FakePlayer {
            #[unsafe(method(startAtTime:error:))]
            fn start(&self, _at: f64, _why: *mut *mut NSError) -> bool {
                true
            }
            #[unsafe(method(sendParameters:atTime:error:))]
            fn send(&self, _all: &NSArray, _at: f64, _why: *mut *mut NSError) -> bool {
                let (n, log) = self.ivars();
                log.turned.lock().unwrap().push(*n);
                !log.refuse.lock().unwrap().contains(n)
            }
        }
    );
    define_class!(
        // SAFETY: as above.
        #[unsafe(super(NSObject))]
        #[ivars = Arc<Log>]
        struct FakeEngine;
        impl FakeEngine {
            #[unsafe(method(setPlaysHapticsOnly:))]
            fn only(&self, _on: bool) {}
            #[unsafe(method(setAutoShutdownEnabled:))]
            fn shutdown(&self, _on: bool) {}
            #[unsafe(method(setStoppedHandler:))]
            fn on_stop(&self, _f: &DynBlock<dyn Fn(isize)>) {}
            #[unsafe(method(setResetHandler:))]
            fn on_reset(&self, _f: &DynBlock<dyn Fn()>) {}
            #[unsafe(method(currentTime))]
            fn time(&self) -> f64 {
                0.
            }
            #[unsafe(method(startAndReturnError:))]
            fn start(&self, _why: *mut *mut NSError) -> bool {
                true
            }
            #[unsafe(method(stopWithCompletionHandler:))]
            fn stop(&self, _done: Option<&DynBlock<dyn Fn(*mut NSError)>>) {
                self.ivars().stopped.fetch_add(1, SeqCst);
            }
            #[unsafe(method_id(createPlayerWithPattern:error:))]
            fn player(&self, pattern: &AnyObject, _why: *mut *mut NSError) -> Retained<FakePlayer> {
                let log = self.ivars().clone();
                let mut pulses = log.pulses.lock().unwrap();
                pulses.push(described(pattern));
                let n = pulses.len() - 1;
                drop(pulses);
                let this = FakePlayer::alloc().set_ivars((n, log));
                // SAFETY: NSObject's initialiser.
                unsafe { msg_send![super(this), init] }
            }
        }
    );
    define_class!(
        // SAFETY: as above.
        #[unsafe(super(NSObject))]
        #[ivars = Arc<Log>]
        struct FakeHaptics;
        impl FakeHaptics {
            #[unsafe(method_id(createEngineWithLocality:))]
            fn engine(&self, _place: &NSString) -> Retained<FakeEngine> {
                let this = FakeEngine::alloc().set_ivars(self.ivars().clone());
                // SAFETY: NSObject's initialiser.
                unsafe { msg_send![super(this), init] }
            }
        }
    );
    fn described(pattern: &AnyObject) -> String {
        let none = std::ptr::null_mut::<*mut NSError>();
        // SAFETY: the header's signature. It gives a dictionary or nil.
        let all: Option<Retained<NSObject>> =
            unsafe { msg_send![pattern, exportDictionaryAndReturnError: none] };
        format!("{:?}", all.unwrap())
    }
    fn motor(log: &Arc<Log>) -> Motor {
        let this = FakeHaptics::alloc().set_ivars(log.clone());
        // SAFETY: NSObject's initialiser. It has the one method that `Engine::start_it` calls.
        let haptics = unsafe {
            let this: Retained<FakeHaptics> = msg_send![super(this), init];
            Retained::cast_unchecked::<GCDeviceHaptics>(this)
        };
        // SAFETY: the framework's own constant.
        Motor::new(&haptics, unsafe { GCHapticsLocalityDefault })
    }
    /// It has rumbled until a second pulse was made, and the first one is over. Gives the time then.
    fn rumbles(motor: &mut Motor, log: &Log) -> Instant {
        let mut now = Instant::now();
        motor.set(20_000, now);
        while log.pulses.lock().unwrap().len() < 2 {
            now = motor.work(now, true).unwrap();
        }
        let end = motor.engine.as_ref().unwrap().end.unwrap();
        log.turned.lock().unwrap().clear();
        end - PULSE / 2
    }
    fn stopped(log: &Log) -> usize {
        log.stopped.load(SeqCst)
    }

    #[test]
    fn a_pulse_that_is_over_does_not_cost_the_one_that_plays() {
        let log = Arc::<Log>::default();
        let mut motor = motor(&log);
        let now = rumbles(&mut motor, &log);
        *log.refuse.lock().unwrap() = vec![0];
        motor.set(60_000, now);
        assert_eq!(*log.turned.lock().unwrap(), [0, 1], "both are told");
        assert_eq!((motor.failures, stopped(&log)), (0, 0));
        assert!(motor.engine.is_some());
    }

    #[test]
    fn an_engine_that_fails_plays_its_last_pulse_to_the_end() {
        let log = Arc::<Log>::default();
        let mut motor = motor(&log);
        let now = rumbles(&mut motor, &log);
        let haptics = motor.haptics.clone();
        *log.refuse.lock().unwrap() = vec![0, 1];
        motor.set(60_000, now);
        assert_eq!(motor.failures, 1);
        let mut pads = Pads::default();
        let motors = vec![motor];
        pads.pads[0] = Some(Pad { haptics, motors });
        pads.wanted[0] = Motors {
            low: 60_000,
            high: 0,
        };
        pads.work();
        assert_eq!(stopped(&log), 0, "it was cut off in the middle");
        std::thread::sleep((now + PULSE / 2).saturating_duration_since(Instant::now()));
        std::thread::sleep(Duration::from_millis(5));
        pads.work();
        assert_eq!(stopped(&log), 1, "it is let go of when it is over");
    }

    /// The match before may have ended with its motors on.
    #[test]
    fn whoever_gets_a_controller_turns_its_motors_down_once() {
        let log = Arc::<Log>::default();
        let mut motor = motor(&log);
        let silence = described(&pulse(0.).unwrap());
        assert_ne!(silence, described(&pulse(1.).unwrap()));
        assert_eq!(*log.pulses.lock().unwrap(), [silence]);
        motor.work(Instant::now(), true);
        assert_eq!(log.pulses.lock().unwrap().len(), 1);
    }

    /// As far as this goes without a controller that has motors: the framework takes our pattern and strengths, and it
    /// has every method we call on an engine.
    #[test]
    fn core_haptics_accepts_the_pulse() {
        assert!(pulse(0.25).is_ok());
        assert_eq!(strength(0.5).len(), 1);
        let has = |class: &AnyClass, selector| {
            assert!(class.instance_method(selector).is_some(), "{selector:?}")
        };
        for selector in [
            sel!(setPlaysHapticsOnly:),
            sel!(setAutoShutdownEnabled:),
            sel!(setStoppedHandler:),
            sel!(setResetHandler:),
            sel!(currentTime),
            sel!(startAndReturnError:),
            sel!(stopWithCompletionHandler:),
            sel!(createPlayerWithPattern:error:),
        ] {
            has(CHHapticEngine::class(), selector);
        }
        has(GCDeviceHaptics::class(), sel!(createEngineWithLocality:));
    }

    #[test]
    fn rumble_without_a_controller_does_nothing() {
        let haptics = Haptics::new();
        haptics.set(0, Motors { low: 1, high: 1 });
        haptics.seat(0, None);
        haptics.stop();
    }

    #[test]
    fn pulses_follow_each_other_and_failures_wait() {
        let now = Instant::now();
        assert_eq!(next_pulse(0., Some(now), None, now), Next::Never);
        assert_eq!(next_pulse(0.5, None, None, now), Next::At(now));
        // Made before the last one ends, so there is no gap.
        assert_eq!(
            next_pulse(0.5, Some(now + PULSE), None, now),
            Next::At(now + PULSE - LEAD)
        );
        let retry = now + Duration::from_secs(4);
        assert_eq!(next_pulse(0.5, None, Some(retry), now), Next::At(retry));
        assert_eq!([1, 2, 3, 4, 9].map(|n| pause(n).as_secs()), [1, 2, 4, 8, 8]);
    }

    /// A DualSense would lose its separate heavy and light rumble otherwise.
    #[test]
    fn an_engine_that_stopped_once_keeps_its_place() {
        assert_eq!(
            [0, 1, 3, 4].map(|n| give_up(true, n)),
            [false, false, false, true]
        );
        assert_eq!([0, 1].map(|n| give_up(false, n)), [false, true]);
    }
}
