//! Voice typing for the keyboard on the screen: one press on the controller, "Ali", and the letters are there.
//!
//! [`Voice`] is the real thing, [`Played`] plays every state without a microphone, for tests and pictures. The keyboard
//! holds either as a [`Listen`]:
//!
//! ```
//! use hn_voice::{Listen, Played, State};
//!
//! // In the app: `Box::new(hn_voice::Voice::new())`. It costs nothing and asks nothing until the first `start`.
//! let mut voice: Box<dyn Listen> = Box::new(Played::says(&["Ali", "Allie", "Aly"]));
//! let mut name = String::new();
//!
//! // The button. While `is_on()`, the same button is `stop()` and B is `cancel()`.
//! voice.start(&["Ali", "Sam"]);
//! let mut now = 0.0;
//! while voice.is_on() {
//!     now += 1.0 / 60.0;
//!     // Once a turn. It never waits.
//!     match voice.look(now) {
//!         State::Off => {}
//!         State::Asking => {}              // "Your Mac is asking. Click Allow on the Mac."
//!         State::Opening => {}             // the key is lit but still: do not speak yet, about 0.3 s
//!         State::Listening { level: _ } => {} // the key and the edge of the name move with `level`, 0 to 1
//!         State::Thinking => {}
//!         State::Heard(all) => name = all[0].clone(), // `all[1..]`: the other choices, none to two
//!         State::Nothing => {}             // the key shakes
//!         State::Cannot(_why) => {}        // the key is dim and says why; the next press tries again
//!     }
//! }
//! assert_eq!(name, "Ali");
//! ```
//!
//! What holds for every [`Listen`]:
//! * [`State::Heard`], [`State::Nothing`] and [`State::Cannot`] come **exactly once**, then it is [`State::Off`]. The
//!   keyboard keeps what it wants to go on showing.
//! * `start` while it is on does nothing; `stop` and `cancel` while it is off do nothing. After `cancel` it is off at
//!   once, and nothing that was said comes later.
//! * What is heard has 1 to 8 letters, a large one first, and only letters, digits, spaces, `'` and `-`. If fewer
//!   places are free in the name, the keyboard cuts it.
//! * Leave the keyboard, start a match or drop the `Voice`: `cancel`, and the microphone is closed.
//!
//! No sound and no text is kept, written down or sent anywhere: `src/mac.rs` has how.
#![deny(unsafe_op_in_unsafe_fn)]

mod ears;
mod mac;
mod names;
mod played;
mod session;
#[cfg(test)]
mod tests;
mod worker;

pub use played::Played;
pub use worker::Voice;

/// The most letters of one choice: the places of a name.
pub const LETTERS: usize = 8;
/// The most choices, the first one counted.
pub const CHOICES: usize = 3;

/// Something that listens for a name. See the top of the crate.
pub trait Listen {
    /// One press. `hints`: names already used here, newest first; the first 100 count.
    fn start(&mut self, hints: &[&str]);
    /// Take what was said so far.
    fn stop(&mut self);
    /// Forget it.
    fn cancel(&mut self);
    /// Once a turn; never waits. `now`: seconds on any clock that only goes forward.
    fn look(&mut self, now: f64) -> State;
    /// From `start` until `look` has given the end of it.
    fn is_on(&self) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Off,
    /// macOS asks, or will in a second, whether Halo may listen. It needs a click on the Mac. Only the first time.
    Asking,
    /// The microphone is being opened. What is said now may be lost.
    Opening,
    /// `level`: how loud it is, 0 to 1.
    Listening {
        level: f32,
    },
    /// The microphone is closed, and the Mac works out what was said.
    Thinking,
    /// One to [`CHOICES`], the best first.
    Heard(Vec<String>),
    /// Nobody said anything, or nothing that could be understood.
    Nothing,
    Cannot(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Halo may not use the microphone, or nobody has answered the question for a minute.
    /// System Settings, Privacy & Security, Microphone.
    Microphone,
    /// The same for understanding speech. System Settings, Privacy & Security, Speech Recognition.
    Speech,
    /// The Mac's own is not there, or silent because the lid is closed. No other one is ever taken.
    NoMicrophone,
    /// macOS cannot understand English without a server here yet: System Settings, Keyboard, Dictation is off or
    /// its language has not been fetched. Halo fetches nothing.
    NotOnThisMac,
    /// Anything else.
    Broken,
}
