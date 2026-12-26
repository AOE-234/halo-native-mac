//! What the game sees and asks for: four players' states and four players' motors.
use crate::{PLAYERS, board::Board};
use hn_abi::{InputHost, services::PadState};
use std::sync::{
    Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU32, Ordering::*},
};

/// `XINPUT_VIBRATION`: the heavy slow motor (left) and the light fast one (right), 0 to 65535.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Motors {
    pub low: u16,
    pub high: u16,
}

/// Where rumble goes. Called only when a player's motors have to change, in order.
pub trait MotorSink: Send + Sync {
    /// Called by the game while it holds the turn, so it must not wait: hand the work to another thread. It must not
    /// call the [`Input`] it belongs to.
    fn set(&self, player: usize, motors: Motors);
}

#[derive(Default)]
struct MotorState {
    /// What the game asked for last.
    wanted: [Motors; PLAYERS],
    /// What the sink was told last.
    running: [Motors; PLAYERS],
    can_rumble: [bool; PLAYERS],
    muted: bool,
    sink: Option<Box<dyn MotorSink>>,
}
impl MotorState {
    fn update(&mut self, on: bool) {
        for player in 0..PLAYERS {
            let motors = if on && !self.muted && self.can_rumble[player] {
                self.wanted[player]
            } else {
                Motors::default()
            };
            if motors != self.running[player] {
                self.running[player] = motors;
                if let Some(sink) = &self.sink {
                    sink.set(player, motors);
                }
            }
        }
    }
}

/// The four players. Fill it with [`Native`](crate::Native), [`Playback`](crate::Playback) or [`publish`](Self::publish).
#[derive(Default)]
pub struct Input {
    board: Board,
    motors: Mutex<MotorState>,
    /// Counts `XInputEnable` changes. Even means on.
    switches: AtomicU32,
}

impl Input {
    pub fn new() -> Self {
        Self::default()
    }

    /// The new state of a player's controller; `None` when it is gone. Its motors are then forgotten.
    pub fn publish(&self, player: usize, pad: Option<PadState>) {
        self.board.write(player, pad);
        if pad.is_none() {
            self.set_can_rumble(player, false);
        }
    }

    /// The packet number and state for XInput. After `XInputEnable(FALSE)` a controller is there but at rest.
    pub fn packet(&self, player: usize) -> Option<(u32, PadState)> {
        let switches = self.switches.load(Acquire);
        let (n, pad) = self.board.read(player)?;
        let pad = if switches.is_multiple_of(2) {
            pad
        } else {
            PadState::default()
        };
        Some((n.wrapping_add(switches), pad))
    }

    /// `XInputEnable`. Off: controllers read as at rest and motors stop, but the last strengths asked for are kept and
    /// used when it is turned on again.
    pub fn enable(&self, on: bool) {
        let mut motors = self.motors();
        if self.is_on() != on {
            self.switches.fetch_add(1, Release);
            motors.update(on);
        }
    }

    /// Stops the motors while the app is in the background.
    pub fn mute(&self, muted: bool) {
        self.change(|m| m.muted = muted);
    }

    /// Whether this player's controller has motors. Forgets what was asked of an earlier controller.
    pub fn set_can_rumble(&self, player: usize, can: bool) {
        self.change(|m| {
            m.can_rumble[player] = can;
            m.wanted[player] = Motors::default();
        });
    }
    pub fn can_rumble(&self, player: usize) -> bool {
        self.motors().can_rumble.get(player).is_some_and(|&can| can)
    }

    /// What a player's motors are doing now. For tests and the referee.
    pub fn running_motors(&self, player: usize) -> Motors {
        self.motors()
            .running
            .get(player)
            .copied()
            .unwrap_or_default()
    }

    /// Replaces the place rumble goes to, and tells the new one what is running.
    pub fn set_motor_sink(&self, sink: Option<Box<dyn MotorSink>>) {
        let mut motors = self.motors();
        if let Some(sink) = &sink {
            for (player, &running) in motors.running.iter().enumerate() {
                if running != Motors::default() {
                    sink.set(player, running);
                }
            }
        }
        motors.sink = sink;
    }

    /// Only sure while the motors are locked.
    fn is_on(&self) -> bool {
        self.switches.load(Relaxed).is_multiple_of(2)
    }
    fn motors(&self) -> MutexGuard<'_, MotorState> {
        self.motors.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn change(&self, f: impl FnOnce(&mut MotorState)) {
        let mut motors = self.motors();
        f(&mut motors);
        motors.update(self.is_on());
    }
}

impl InputHost for Input {
    fn pad(&self, player: usize) -> Option<PadState> {
        self.board.read(player).map(|(_, pad)| pad)
    }
    fn rumble(&self, player: usize, low: u16, high: u16) {
        if player < PLAYERS {
            self.change(|m| {
                // A controller without motors has nothing to remember.
                if m.can_rumble[player] {
                    m.wanted[player] = Motors { low, high };
                }
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// Writes down what the motors were told.
    #[derive(Clone, Default)]
    pub struct Told(pub Arc<Mutex<Vec<(usize, u16, u16)>>>);
    impl MotorSink for Told {
        fn set(&self, player: usize, m: Motors) {
            self.0.lock().unwrap().push((player, m.low, m.high));
        }
    }
    impl Told {
        pub fn take(&self) -> Vec<(usize, u16, u16)> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    pub fn four_players() -> (Input, Told) {
        let (input, told) = (Input::new(), Told::default());
        input.set_motor_sink(Some(Box::new(told.clone())));
        for p in 0..PLAYERS {
            input.publish(p, Some(PadState::default()));
            input.set_can_rumble(p, true);
        }
        (input, told)
    }

    #[test]
    fn each_player_has_two_motors_of_their_own() {
        let (input, told) = four_players();
        input.rumble(0, 65535, 0);
        input.rumble(3, 0, 1000);
        input.rumble(3, 0, 1000); // the same again is not sent again
        input.rumble(4, 1, 1);
        assert_eq!(told.take(), [(0, 65535, 0), (3, 0, 1000)]);
        assert_eq!(input.running_motors(3), Motors { low: 0, high: 1000 });
        assert_eq!(input.running_motors(9), Motors::default());
    }

    #[test]
    fn unplugging_stops_the_motors_and_a_new_controller_starts_still() {
        let (input, told) = four_players();
        input.rumble(1, 5, 6);
        input.publish(1, None);
        input.publish(1, Some(PadState::default()));
        input.set_can_rumble(1, true);
        assert_eq!(told.take(), [(1, 5, 6), (1, 0, 0)]);
    }

    #[test]
    fn off_keeps_the_last_request_for_later() {
        let (input, told) = four_players();
        let pad = PadState {
            buttons: 1,
            ..PadState::default()
        };
        input.publish(0, Some(pad));
        let before = input.packet(0).unwrap();
        input.rumble(0, 7, 8);
        input.enable(false);
        input.enable(false);
        input.rumble(0, 9, 9);
        let off = input.packet(0).unwrap();
        assert_eq!(off.1, PadState::default());
        input.enable(true);
        assert_eq!(told.take(), [(0, 7, 8), (0, 0, 0), (0, 9, 9)]);
        // A game that skips packets it has seen must notice both changes.
        let after = input.packet(0).unwrap();
        assert_eq!(after.1, pad);
        assert!(before.0 != off.0 && off.0 != after.0 && before.0 != after.0);
    }

    #[test]
    fn the_background_is_silent() {
        let (input, told) = four_players();
        input.rumble(2, 3, 3);
        input.mute(true);
        input.rumble(2, 4, 4);
        input.mute(false);
        assert_eq!(told.take(), [(2, 3, 3), (2, 0, 0), (2, 4, 4)]);
    }

    #[test]
    fn a_controller_without_motors_is_never_told() {
        let (input, told) = four_players();
        input.set_can_rumble(0, false);
        input.rumble(0, 1, 1);
        assert!(told.take().is_empty());
        assert!(!input.can_rumble(0) && input.can_rumble(1) && !input.can_rumble(8));
    }
}
