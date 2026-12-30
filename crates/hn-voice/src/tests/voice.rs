//! The thread and the slot, with a made-up Mac and the real clock.
use super::{Fake, all};
use crate::{
    Listen, State, Voice, Why,
    session::{Allowed, Hearing, Mac, Question},
};
use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering::*},
        mpsc::{Receiver, channel},
    },
    thread::sleep,
    time::{Duration, Instant},
};

fn voice(mac: &Fake) -> (Voice, Arc<AtomicU32>) {
    let (made, mac) = (Arc::new(AtomicU32::new(0)), mac.clone());
    let count = made.clone();
    let make = move || {
        count.fetch_add(1, Relaxed);
        Box::new(mac.clone()) as Box<dyn Mac>
    };
    (Voice::with(Arc::new(make)), made)
}
/// Looks until it fits, for ten seconds at most.
#[track_caller]
fn until(v: &mut Voice, what: impl Fn(&State) -> bool) -> State {
    let zero = Instant::now();
    loop {
        let now = zero.elapsed().as_secs_f64();
        let state = v.look(now);
        if what(&state) {
            return state;
        }
        assert!(now < 10.0, "{state:?}");
        sleep(Duration::from_millis(5));
    }
}
fn is_listening(s: &State) -> bool {
    matches!(s, State::Listening { .. })
}

#[test]
fn nothing_before_the_first_press() {
    let mac = Fake::new();
    let (mut v, made) = voice(&mac);
    v.stop();
    v.cancel();
    assert_eq!(v.look(0.0), State::Off);
    assert!(!v.is_on() && made.load(Relaxed) == 0);
    // The real one too: no thread, no framework.
    let mut v = Voice::new();
    assert_eq!(v.look(0.0), State::Off);
}
#[test]
fn a_name_twice_and_a_cancel_between() {
    let mac = Fake::new();
    let (mut v, made) = voice(&mac);
    for name in ["Ali", "Sam"] {
        v.start(&["Kim"]);
        until(&mut v, is_listening);
        // A second press of `start` while it runs changes nothing.
        v.start(&["Other"]);
        v.stop();
        until(&mut v, |s| *s == State::Thinking);
        mac.set().hearings.push_back(Hearing::Last(all(&[name])));
        let heard = until(&mut v, |s| matches!(s, State::Heard(_)));
        assert_eq!(heard, State::Heard(all(&[name])));
        assert!(!v.is_on() && v.look(99.0) == State::Off);

        v.start(&[]);
        until(&mut v, is_listening);
        mac.set().hearings.push_back(Hearing::Last(all(&["late"])));
        v.cancel();
        assert_eq!(v.look(0.0), State::Off);
        sleep(Duration::from_millis(60));
        assert!(v.look(0.0) == State::Off && !mac.set().is_open);
        mac.set().hearings.clear();
    }
    assert!(made.load(Relaxed) == 1 && mac.set().opened == 4);
}
#[test]
fn dropped_in_the_middle_closes_the_microphone() {
    let mac = Fake::new();
    let (mut v, _) = voice(&mac);
    v.start(&[]);
    until(&mut v, is_listening);
    drop(v);
    sleep(Duration::from_millis(100));
    assert!(!mac.set().is_open);
}

/// A call into macOS that does not come back until it is let go.
struct Stuck(Fake, Arc<Mutex<Receiver<()>>>);
impl Mac for Stuck {
    fn has_microphone(&mut self) -> bool {
        true
    }
    fn allowed(&mut self, _: Question) -> Allowed {
        Allowed::Yes
    }
    fn ask(&mut self, _: Question) {}
    fn open(&mut self, hints: &[String]) -> Result<(), Why> {
        let _ = self.1.lock().unwrap_or_else(PoisonError::into_inner).recv();
        self.0.open(hints)
    }
    fn sound(&mut self, into: &mut Vec<f32>) -> f64 {
        self.0.sound(into)
    }
    fn heard(&mut self) -> Option<Hearing> {
        None
    }
    fn end(&mut self) {}
    fn close(&mut self) {
        self.0.close();
    }
}
#[test]
fn look_does_not_wait_for_a_mac_that_hangs() {
    let mac = Fake::new();
    let (go, wait) = channel();
    let (m, wait) = (mac.clone(), Arc::new(Mutex::new(wait)));
    let mut v = Voice::with(Arc::new(move || Box::new(Stuck(m.clone(), wait.clone()))));
    v.start(&[]);
    sleep(Duration::from_millis(100));
    let zero = Instant::now();
    assert_eq!(v.look(0.0), State::Opening);
    assert_eq!(v.look(14.0), State::Opening);
    assert_eq!(v.look(16.0), State::Cannot(Why::Broken));
    assert_eq!(v.look(16.1), State::Off);
    assert!(zero.elapsed() < Duration::from_millis(50));
    // When macOS lets go of it at last, nothing stays open.
    go.send(()).unwrap();
    sleep(Duration::from_millis(200));
    assert!(mac.set().opened == 1 && !mac.set().is_open);
}
