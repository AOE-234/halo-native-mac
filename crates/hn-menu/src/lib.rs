//! The menu before a match, ported from Halo Couch's lobby. All but [`ui::Window`] is state in, state out, so that it
//! runs in a test as it does in the app.
//!
//! * [`Front`]: what the app shows first. It gives out the menu only when everything is prepared ([`Prepare`]).
//! * [`Room`]: the menu itself. Feed it [`Party::update`]'s actions, draw what it says, and carry out its [`Command`]s.
//! * [`MatchPlan`]: the choice of game, mode, rules, map, layout, difficulty and skulls out of a [`CollectionData`].
//! * [`LaunchRequest`]: the finished choice, checked, for the part that starts a match. It also goes through JSON.
//! * [`Places`]: the private folder with our Forge maps, films and settings. Never one of Halo Couch's.
//! * [`Checkpoints`]: what a campaign match keeps there to go on from.
//!
//! * [`lock_file`]: whose turn it is, among several programs. [`new_file`]: never writes through a link.
//! * [`Desk`]: the menu with its keys, mouse, controllers and report lines. It ends in an [`Outcome`].
//! * [`ui`]: how it looks, and the macOS window. Nothing here starts a game.
#![deny(unsafe_op_in_unsafe_fn)]

mod catalog;
mod checkpoints;
mod connect;
mod desk;
mod fits;
mod guide;
mod inspect;
mod known;
mod launch;
mod lock;
mod memory;
mod names;
mod nobody;
mod offers;
mod pads;
mod places;
mod plan;
mod prepare;
mod room;
mod skulls;
mod writer;
pub use writer::Writer;
pub mod ui;

pub use catalog::*;
pub use checkpoints::Checkpoints;
pub use connect::{Connecting, XboxStep};
pub use desk::{Desk, Outcome};
pub use fits::{Fits, refusal};
pub use guide::Objective;
pub use known::Remembered;
pub use launch::{
    Ended, Holder, Kind, LaunchRequest, Output, Picture, Screen, SeatRequest, Sound, View,
    split_screen,
};
pub use lock::{lock_file, new_file};
pub use memory::{Memory, Since};
pub use names::{Key, LETTERS, Layer, Names, Typing, clean};
pub use offers::{Offer, offers};
pub use pads::{Charge, Control, Device, Family, HOLD, InputAction, PadLabels, Party, Seat};
pub use places::{Film, Made, Places, Progress};
pub use plan::{MatchPlan, Shelves};
pub use prepare::{Front, LEFT_OUT, NOT_ALLOWED, Prepare, Report, Stage, Why, stop_words};
pub use room::{Command, Room, ScreenPage, Setting, Shelf, Zone};
pub use skulls::{SKULLS, Skull, skulls_of};
