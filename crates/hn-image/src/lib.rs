//! Puts the game's own files in memory at the addresses their code was converted for, and turns addresses into functions.
//!
//! * [`Loader`]: [`ImageLoader`](hn_abi::ImageLoader) for the whole program. Load companions before the engine: an import
//!   goes to a loaded image first and to [`Win32Host::function`](hn_abi::Win32Host::function) otherwise.
//! * [`hn_call_guest`], [`hn_dispatch`], [`hn_guest_function`]: calls through addresses.
//! * Thread environment blocks, with every image's thread data (`environment.rs`).
//!
//! **No page here is ever executable.** The original code is data to us; what runs is the converted code in the program.
//!
//! Changes to a loaded image's memory hold the turn, like every other access to game memory.
mod call;
mod environment;
mod loader;
pub mod pe;

pub use call::{describe, hn_call_guest, hn_dispatch, hn_guest_function};
pub use environment::{ENVIRONMENTS, live_environments};
pub use loader::{
    HOST_PAGE, ImagePages, LoadedImage, Loader, PAGE, SlotTable, hn_slot_tables, page_flags,
};
