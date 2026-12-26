//! What the Master Chief Collection's own program does for an engine, without that program: version 70 of the interface,
//! ported from Halo Couch's match host. Nothing here belongs to one engine. An engine's own numbers come in as
//! [`EngineRules`].
//!
//! * [`Mcc`]: starts a match, reports its progress, pauses it, saves a Forge layout and ends it.
//! * [`options`]: the start options, as the block of bytes that an engine reads.
//! * [`catalogue`]: an engine's own reading of every rule and layout file.
//! * [`frame_time`]: 60 game steps in each real second, for the engines that count a late picture twice.
//! * [`off_turn`]: unpacking files and decoding sound beside the rest of the game.
//! * [`Folders`]: where the game may read and write. Never Halo Couch's folders.
//!
//! **Offline.** Nothing here opens a connection, and `checks/P2.3.zsh` looks for the functions that could.

/// One line on stderr.
macro_rules! note {
    ($($arg:tt)*) => { eprintln!("[mcc] {}", format_args!($($arg)*)) };
}

mod callbacks;
mod catalogue;
mod checksum;
mod engine;
mod folders;
pub mod frame_time;
mod host;
pub mod off_turn;
pub mod options;
mod rules;
mod session;
mod text;

pub use catalogue::{CatalogueRow, catalogue};
pub use checksum::{hex, sha256_file};
pub use engine::{Engine, on_game_thread};
pub use folders::{DRIVE, Folders, valid_asset};
pub use host::{ClassicLauncher, ClassicMatch, ClassicStart, Mcc, NOT_STARTED, SaveResult};
pub use options::{BLOCK_SIZE, Extra, Settings, Table};
pub use rules::{EngineRules, ModeRules};
pub use session::Parts;
