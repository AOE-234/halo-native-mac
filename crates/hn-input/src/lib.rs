//! Controllers, keyboard, mouse and rumble for one to four players on this Mac.
//!
//! * [`Input`] holds the newest state of the four players and what their motors should do. It is `hn-abi`'s
//!   [`InputHost`](hn_abi::InputHost), and the [`xinput`] functions read it too. Reading never takes a lock.
//! * [`Native`] fills it from Apple's GameController framework and drives the motors through Core Haptics. Controllers that
//!   the framework does not read, or not well, it reads itself: [`Readers`] says which.
//! * [`Playback`] fills it from a [`Script`] instead: the same game ticks give the same input every time, with no
//!   controller attached.
//! * [`Hub`] is the part in between that knows no Apple type: who sits where, what keys mean, when input is let go.
//! * For a lobby: [`Hub::devices`] lists the controllers, [`pairing`] leads a player through connecting one, [`finding`]
//!   decides which one that Bluetooth hears is paired, [`seating`] has the rules for the four places, and [`glyphs`] says what is printed on a button.
#![deny(unsafe_op_in_unsafe_fn)]

mod arbiter;
mod board;
pub mod finding;
pub mod glyphs;
mod guard;
mod haptics;
mod hub;
mod input;
mod keys;
mod mac;
mod native;
mod pad;
pub mod pairing;
mod proto;
mod script;
pub mod seating;
pub mod words;
pub mod xinput;

pub use glyphs::{Control, Family, Glyph, Kind};
pub use hub::{Battery, DeviceId, DeviceInfo, DeviceStatus, Hub, Join, Motion, Taken, Transport};
pub use input::{Input, MotorSink, Motors};
pub use keys::{Action, Bindings, Key};
pub use native::{Native, Options, Readers, read_gamepad};
pub use pad::{RawPad, Tuning, button};
pub use script::{Playback, Row, Script, ScriptError};

/// The most players one Mac can hold: XInput's limit, and every engine's.
pub const PLAYERS: usize = 4;

/// Players 1 to 4 in red, green and blue: blue, red, green, gold. The one table for a controller's light and for
/// everything a menu draws of that player, so that nobody looks for a gold seat with a purple light in their hands.
pub const PLAYER_COLORS: [[u8; 3]; PLAYERS] = [
    [40, 120, 255],
    [255, 55, 50],
    [40, 215, 100],
    [255, 190, 25],
];
