//! [`Voice`]: the session on a thread of its own, and a slot between the two that nobody waits for.
use crate::{
    Listen, State, Why,
    mac::TheMac,
    session::{Mac, Session},
};
use std::{
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

/// Between two turns of the session.
const TURN: Duration = Duration::from_millis(20);
/// A sign of life is due every turn. Without one for so long, in the caller's seconds, a call into macOS hangs. The first
/// one loads the framework and the model.
const HANGS: f64 = 15.0;

enum Order {
    Start(u64, Vec<String>),
    Stop,
    Cancel,
}
/// What the thread says: which press it is about, how many turns it has made, and the state.
type Slot = Arc<Mutex<(u64, u64, State)>>;
type Make = Arc<dyn Fn() -> Box<dyn Mac> + Send + Sync>;

/// Listens with the Mac's own microphone. Nothing is loaded, opened or asked before the first `start`.
pub struct Voice {
    make: Make,
    thread: Option<(Sender<Order>, Slot)>,
    /// Counts the presses, so that nothing from an earlier one can come late.
    press: u64,
    /// The last state, while it is on.
    on: Option<State>,
    /// The newest sign of life, and when it was seen.
    turns: u64,
    seen: Option<f64>,
}
impl Default for Voice {
    fn default() -> Self {
        Self::new()
    }
}
impl Voice {
    pub fn new() -> Self {
        Self::with(Arc::new(|| Box::new(TheMac::new())))
    }
    pub(crate) fn with(make: Make) -> Self {
        Self {
            make,
            thread: None,
            press: 0,
            on: None,
            turns: 0,
            seen: None,
        }
    }
    fn order(&mut self, order: Order) -> bool {
        let sent = self
            .thread
            .as_ref()
            .is_some_and(|(to, _)| to.send(order).is_ok());
        if !sent {
            self.thread = None;
        }
        sent
    }
}
impl Listen for Voice {
    fn start(&mut self, hints: &[&str]) {
        if self.on.is_some() {
            return;
        }
        self.press += 1;
        (self.turns, self.seen) = (0, None);
        self.on = Some(State::Opening);
        let hints: Vec<String> = hints.iter().take(100).map(|h| (*h).to_owned()).collect();
        if self.order(Order::Start(self.press, hints.clone())) {
            return;
        }
        let (to, orders) = channel();
        let slot = Slot::new(Mutex::new((0, 0, State::Off)));
        let (make, says) = (self.make.clone(), slot.clone());
        let run = move || run(make(), &orders, &says);
        // If there is no thread to be had, `look` finds no sign of life and says so.
        if thread::Builder::new()
            .name("voice".into())
            .spawn(run)
            .is_ok()
        {
            self.thread = Some((to, slot));
            self.order(Order::Start(self.press, hints));
        }
    }
    fn stop(&mut self) {
        if self.on.is_some() {
            self.order(Order::Stop);
        }
    }
    fn cancel(&mut self) {
        if self.on.take().is_some() {
            self.order(Order::Cancel);
        }
    }
    fn look(&mut self, now: f64) -> State {
        let Some(last) = &mut self.on else {
            return State::Off;
        };
        // Held only while a state is put in. If that is just now, the next turn sees it.
        if let Some(mut slot) = self.thread.as_ref().and_then(|(_, s)| s.try_lock().ok())
            && slot.0 == self.press
            && slot.1 != self.turns
        {
            self.turns = slot.1;
            self.seen = Some(now);
            // Taken out, so that no name stays behind.
            *last = std::mem::replace(&mut slot.2, State::Off);
        }
        if now - *self.seen.get_or_insert(now) >= HANGS || self.thread.is_none() {
            // The thread ends, and closes the microphone, as soon as macOS lets go of it. The next press gets a new one.
            self.thread = None;
            *last = State::Cannot(Why::Broken);
        }
        let state = last.clone();
        if matches!(
            state,
            State::Off | State::Heard(_) | State::Nothing | State::Cannot(_)
        ) {
            self.on = None;
        }
        state
    }
    fn is_on(&self) -> bool {
        self.on.is_some()
    }
}

/// Until the `Voice` is gone.
fn run(mac: Box<dyn Mac>, orders: &Receiver<Order>, slot: &Slot) {
    let zero = Instant::now();
    let mut session = Session::new(mac);
    let (mut press, mut turns) = (0, 0);
    loop {
        let order = if session.is_off() {
            orders.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            orders.recv_timeout(TURN)
        };
        let now = zero.elapsed().as_secs_f64();
        let state = match order {
            Ok(Order::Start(number, hints)) => {
                press = number;
                session.start(now, hints)
            }
            Ok(Order::Stop) if !session.is_off() => session.stop(now),
            // Too late: its end has been said.
            Ok(Order::Stop) => continue,
            Ok(Order::Cancel) => {
                session.cancel();
                State::Off
            }
            Err(RecvTimeoutError::Timeout) => session.turn(now),
            Err(RecvTimeoutError::Disconnected) => return session.cancel(),
        };
        turns += 1;
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = (press, turns, state);
    }
}
