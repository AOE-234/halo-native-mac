//! What every part of Halo Native agrees on. Nothing here does the work of a part: it is the list of types, rules and
//! traits that lets the parts be built at the same time. Only the integrator edits this crate.
//!
//! * [`GuestCtx`]: the game's registers, as converted code keeps them.
//! * [`host_fn!`]: the one way to write a Rust function that has game code above it on the stack.
//! * [`hooks`]: the places where the referee may listen, fixed when the program is linked.
//! * [`loud_stop`] and [`install_fault_net`]: how the program ends when something is missing or wrong.
//! * [`services`]: one trait per part.
//!
//! `include/hn_abi.h` says the same for converted C.
#![warn(clippy::undocumented_unsafe_blocks)]
mod ctx;
mod exit;
pub mod hooks;
mod host;
pub mod image;
pub mod loading;
pub mod memory;
mod net;
pub mod pipeline;
pub mod services;
mod thread;

pub use ctx::{GuestCtx, Xmm};
pub use exit::*;
pub use hooks::HookOriginalFn;
pub use host::{
    ArgReader, GuestArg, GuestFn, GuestRet, HostFunction, call_guest, enter_guest, finish,
};
pub use net::{exit_code_for, install_fault_net, net_is_installed};
pub use services::{
    AudioHost, D3D11Backend, HostError, HostResult, ImageLoader, InputHost, MccHost, Presenter,
    ShaderArchive, TurnScheduler, Win32Host,
};
pub use thread::{set_thread_environment, thread_block, thread_environment};
