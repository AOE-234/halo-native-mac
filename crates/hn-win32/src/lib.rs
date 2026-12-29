//! Windows for the game: `kernel32`, the C runtime and what else the engines import, and all of the game's memory.
//!
//! * [`Windows`] is hn-abi's [`Win32Host`]. Call [`install`] once, then load images.
//! * The older, rarely used half is borrowed C (`c/README.md`). It keeps the same rules: whoever touches game memory has
//!   the turn, nothing waits while it has the turn, and every game block comes from `memory.rs`.
//! * Threads and fibers are hn-turn's. Maths, sound and controllers come straight from hn-math, hn-audio and hn-input; the
//!   app still calls `XAudioHost::install` and `xinput::install` before the engine starts.
//! * Graphics and exceptions stop by name until the app hands them in with [`provide`], before it loads an image.
//! * A folder of `C:` that another part looks after is a [`MappedFolder`].
//!
//! **The game may write only in the player's own folder** and in mapped ones; everything else is refused as "access denied". Nothing here
//! opens a network connection.
mod bcrypt;
mod critical;
mod dinput;
mod fibers;
mod files;
mod glue;
pub use glue::copy_outside;
mod heap;
mod locks;
mod memory;
mod modules;
mod msvcp;
mod net;
pub use net::idle_socket;
mod rsa;
mod sort;
pub mod sound_devices;
mod sound_maths;
mod streams;
mod table;
mod time;
pub mod user32;
mod winmm;

pub use files::{MappedFolder, PathMapper};
pub use heap::hn_live_allocations;
pub use modules::start_image;
pub use table::{all_functions, provide};
pub use time::{stand_still, tick_count_ms, timer_clock, uptime_ticks};

use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, Win32Host, loud_stop,
    memory::{LiveAllocation, MemoryRange, Protection},
};
use hn_image::{Loader, page_flags};
use hn_turn::Turns;
use std::{ffi::CString, path::PathBuf, sync::OnceLock};

/// What the Windows functions need to know about this program.
pub struct Setup {
    /// [`install`] gives it the loader, so nobody else calls `use_images`.
    pub turns: &'static Turns,
    /// The folder on `C:` that the game thinks it lies in, such as `Halo`.
    pub name: String,
    /// The game's own files. Read only.
    pub game_folder: PathBuf,
    /// The game writes here and in the `mapped` folders, nowhere else.
    pub user_folder: PathBuf,
    pub command_line: String,
    /// Where the game thinks a DLL lies, if not in its main folder: file name, then path from there.
    pub module_paths: Vec<(String, String)>,
    pub mapped: Vec<MappedFolder>,
}

static SETUP: OnceLock<Setup> = OnceLock::new();

pub(crate) fn setup() -> &'static Setup {
    match SETUP.get() {
        Some(setup) => setup,
        None => loud_stop("a Windows function before hn_win32::install"),
    }
}

/// Once, before any game code runs.
pub fn install(setup: Setup) -> HostResult<()> {
    let text = |what: &str| CString::new(what).map_err(|_| HostError("a zero in a path".into()));
    let path = |path: &PathBuf| {
        if path.is_absolute() {
            text(&path.to_string_lossy())
        } else {
            Err(HostError(format!("not a full path: {}", path.display())))
        }
    };
    let name = text(&setup.name)?;
    let (game, user) = (path(&setup.game_folder)?, path(&setup.user_folder)?);
    let command_line = text(&setup.command_line)?;
    // Folders that every Windows has. `home` is C:\Users\Player and `c` the rest of C:.
    for folder in [
        "home/AppData/Local/Temp",
        "home/AppData/LocalLow",
        "home/AppData/Roaming",
        "home/Documents",
        "c/ProgramData",
    ] {
        let folder = setup.user_folder.join(folder);
        std::fs::create_dir_all(&folder)
            .map_err(|e| HostError(format!("cannot make {}: {e}", folder.display())))?;
    }
    let roots = files::roots(&setup.mapped)?;
    let turns = setup.turns;
    if SETUP.set(setup).is_err() {
        return Err(HostError("Windows is installed already".into()));
    }
    turns.use_images(&Loader);
    // SAFETY: C strings, which both functions copy.
    unsafe {
        glue::k32_file_init(name.as_ptr(), game.as_ptr(), user.as_ptr());
        for root in &roots {
            glue::k32_file_allow(root.as_ptr());
        }
        glue::k32_init(command_line.as_ptr());
    }
    Ok(())
}

/// The return address of the function that is running: the place in the game that called it.
pub(crate) fn asked_by(ctx: *const GuestCtx) -> u64 {
    // SAFETY: a host function starts with the return address at `[rsp]` and does not move `rsp`.
    unsafe { ((*ctx).rsp as *const u64).read() }
}

fn flags(protection: Protection) -> u32 {
    match protection {
        Protection::None => page_flags::NO_ACCESS,
        Protection::Read => page_flags::READ_ONLY,
        Protection::ReadWrite => page_flags::READ_WRITE,
    }
}

fn refused(what: &str, why: memory::Refusal) -> HostError {
    HostError(format!("game memory: {what} refused ({why:?})"))
}

/// The program's one Windows. Its state is shared, so every copy of this is the same.
#[derive(Clone, Copy, Debug, Default)]
pub struct Windows;

impl Win32Host for Windows {
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction> {
        table::find(dll, name)
    }
    fn allocate(
        &self,
        at: Option<u64>,
        size: u64,
        protection: Protection,
    ) -> HostResult<MemoryRange> {
        let flags = flags(protection);
        memory::reserve(at, size, Some(flags), flags, false, 0)
            .map_err(|why| refused("a new range", why))
    }
    fn free(&self, address: u64) -> HostResult<()> {
        memory::release(address).map_err(|why| refused("freeing", why))
    }
    fn protect(&self, range: MemoryRange, protection: Protection) -> HostResult<()> {
        memory::protect(range.address, range.size, flags(protection))
            .map(drop)
            .map_err(|why| refused("a new protection", why))
    }
    fn live_allocations(&self, see: &mut dyn FnMut(LiveAllocation)) {
        memory::live(see);
    }
}
