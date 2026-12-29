//! One trait per part of the app, so that the parts can be built at the same time and tested with stand-ins.
//!
//! The traits hold only what one part needs from *another*. What the game itself calls (Windows functions, Direct3D and
//! XAudio2 methods) goes through [`GuestFn`]s and is not repeated here. Game objects are named by their game address.
//!
//! Rules for every implementation (plan 1.2):
//! * Whoever reads or writes game memory holds the turn, and every blocking call gives it up first.
//! * The sound callback, Metal's callbacks and the encoder thread never ask for the turn.
//! * An unfinished method calls [`loud_stop`](crate::loud_stop) with its name. It never makes up an answer.
use crate::{
    GuestFn, HostFunction,
    exit::{EXIT_MISSING_PIPELINE, stop},
    image::ConvertedImage,
    memory::{LiveAllocation, MemoryRange, Protection},
    pipeline::PipelineDesc,
};
use std::{ffi::c_void, fmt, path::Path, ptr::NonNull, time::Duration};

/// Why something could not be done, in a sentence a person can read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError(pub String);
impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for HostError {}
impl From<String> for HostError {
    fn from(text: String) -> Self {
        Self(text)
    }
}
pub type HostResult<T> = Result<T, HostError>;

// --- hn-turn ---

/// How a game thread starts: `entry(argument)` on a game stack of its own.
#[derive(Clone, Copy, Debug)]
pub struct ThreadStart {
    pub entry: GuestFn,
    pub argument: u64,
    pub stack_size: u64,
    /// The number the game gave Windows. It orders hn-turn's queue and never reaches macOS.
    pub priority: i32,
    /// The thread waits for [`TurnScheduler::resume`] before it runs.
    pub suspended: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThreadId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FiberId(pub u32);

/// Turns, threads and fibers. One thread at a time runs game code or touches game memory.
pub trait TurnScheduler: Send + Sync {
    /// Waits for the turn. Taking it twice on one thread stops loudly.
    fn enter(&self);
    /// Gives the turn up.
    fn leave(&self);
    fn holds_turn(&self) -> bool;
    /// Lets a waiting thread go first, if there is one.
    fn give_way(&self);

    fn spawn(&self, start: ThreadStart) -> HostResult<ThreadId>;
    fn resume(&self, thread: ThreadId) -> HostResult<()>;
    /// Waits, without the turn, until the thread has ended. `None` when the time is up.
    fn join(&self, thread: ThreadId, limit: Option<Duration>) -> Option<u32>;
    fn current_thread(&self) -> ThreadId;
    fn set_priority(&self, thread: ThreadId, priority: i32);
    /// The number last given, by [`ThreadStart`] or `set_priority`.
    fn priority(&self, thread: ThreadId) -> i32;

    fn convert_thread_to_fiber(&self, argument: u64) -> HostResult<FiberId>;
    /// Makes the current fiber an ordinary thread again. An error if it is not a fiber.
    fn convert_fiber_to_thread(&self) -> HostResult<()>;
    fn create_fiber(&self, start: ThreadStart) -> HostResult<FiberId>;
    /// Returns when another fiber switches back to this one. The turn stays with the thread.
    fn switch_to_fiber(&self, fiber: FiberId);
    fn delete_fiber(&self, fiber: FiberId);
}

/// Runs something that may block, without the turn, and takes the turn back afterwards, also when a game exception
/// passes through.
pub fn blocking<R>(turns: &dyn TurnScheduler, work: impl FnOnce() -> R) -> R {
    struct TakeBack<'a>(&'a dyn TurnScheduler);
    impl Drop for TakeBack<'_> {
        fn drop(&mut self) {
            self.0.enter();
        }
    }
    turns.leave();
    let _take_back = TakeBack(turns);
    work()
}

// --- hn-image ---

/// Loads images, and turns addresses into functions.
pub trait ImageLoader: Send + Sync {
    /// Checks the file's SHA-256, puts its contents at `image.base`, moves every address and binds every import through
    /// `windows`. Does not run the start-up code.
    fn load(
        &self,
        image: &'static ConvertedImage,
        file: &Path,
        windows: &dyn Win32Host,
    ) -> HostResult<MemoryRange>;
    /// The function at an address of an image or of the host-function range. `None` is for the caller to stop at,
    /// with the caller's address and the target.
    fn function_at(&self, target: u64) -> Option<GuestFn>;
    /// The address game code can call `function` by. The same function gets the same address.
    fn address_of(&self, function: &HostFunction) -> u64;
    /// `GetProcAddress`.
    fn export(&self, image_base: u64, name: &str) -> Option<u64>;
    /// Makes a thread environment block with the thread blocks of every loaded image. The new thread gives it to
    /// [`set_thread_environment`](crate::set_thread_environment) and `gs_base`.
    fn create_thread_environment(&self, stack: MemoryRange) -> HostResult<NonNull<u8>>;
    /// # Safety
    /// The block came from `create_thread_environment` and its thread runs no more game code.
    unsafe fn free_thread_environment(&self, block: NonNull<u8>);
}

// --- hn-win32 ---

/// What an import from another of the game's own files gets in place of the function it names.
#[derive(Clone, Copy, Debug)]
pub enum InFront {
    /// Ours. It can reach the one behind it with [`ImageLoader::export`].
    Ours(HostFunction),
    /// Another function of the same file.
    Export(&'static str),
}

/// Windows functions and game memory.
pub trait Win32Host: Send + Sync {
    /// The function behind an import. Every import gets one: those not written yet stop by name when called. `None`
    /// means that nobody has heard of it, and loading fails.
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction>;
    /// For an import from a file that is loaded and converted, which nearly always gets that file's own function: `None`.
    fn in_front_of(&self, _dll: &str, _name: &str) -> Option<InFront> {
        None
    }
    /// Whole pages of zeroed game memory, anywhere in [`HEAP`](crate::memory::HEAP) or at a fixed place.
    fn allocate(
        &self,
        at: Option<u64>,
        size: u64,
        protection: Protection,
    ) -> HostResult<MemoryRange>;
    fn free(&self, address: u64) -> HostResult<()>;
    /// Changes what the game may do with whole pages that are in use.
    fn protect(&self, range: MemoryRange, protection: Protection) -> HostResult<()>;
    /// Calls `see` for every live allocation, small ones included, by rising address. The referee's
    /// recorder gets it through [`hn_live_allocations`](crate::hooks::hn_live_allocations).
    fn live_allocations(&self, see: &mut dyn FnMut(LiveAllocation));
}

// --- hn-metal ---

/// A pipeline of the open archive: an `id<MTLRenderPipelineState>` or `id<MTLComputePipelineState>`, kept alive by the
/// archive for as long as the program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipeline(pub NonNull<c_void>);
// SAFETY: Metal's pipeline states may be sent to and used from any thread.
unsafe impl Send for Pipeline {}
// SAFETY: Metal's pipeline states are immutable once created and safe to share across threads.
unsafe impl Sync for Pipeline {}

/// The pipelines that were built ahead. Opening, checking and rebuilding the archive is hn-metal's own business.
pub trait ShaderArchive: Send + Sync {
    /// Never compiles. `None` when the archive does not have it.
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline>;
    fn count(&self) -> usize;
    /// The pipeline, or a stop that prints its full description. Nothing else is ever drawn in its place.
    fn require(&self, desc: &PipelineDesc) -> Pipeline {
        self.find(desc)
            .unwrap_or_else(|| stop(EXIT_MISSING_PIPELINE, &not_built_ahead(desc)))
    }
}

/// How a missing pipeline is written down, in the stop and in the list of what a match left out: all that the list
/// builders need to add it.
pub fn not_built_ahead(desc: &PipelineDesc) -> String {
    format!("pipeline not built ahead: {desc:?}")
}

// --- hn-d3d11 ---

/// The Direct3D objects an engine is started with, by game address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsObjects {
    pub device: u64,
    pub context: u64,
    pub swap_chain: u64,
}

/// One finished picture: an `id<MTLTexture>` that stays valid until [`Presenter::present`] returns. The presenter
/// retains what it needs for longer.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub texture: NonNull<c_void>,
    pub width: u32,
    pub height: u32,
    /// Counts up by one for every picture the game finished.
    pub number: u64,
    /// The 60-a-second game step this picture shows, or is on its way to.
    pub game_step: u64,
    /// Time the turn was held, and time spent encoding, for this picture.
    pub turn: Duration,
    pub encode: Duration,
}

pub trait D3D11Backend: Send + Sync {
    /// Makes the device, its immediate context and a swap chain of this size in game memory. Every finished picture
    /// goes to `presenter`, from the encoder thread.
    fn create(
        &self,
        width: u32,
        height: u32,
        archive: &'static dyn ShaderArchive,
        presenter: &'static dyn Presenter,
    ) -> HostResult<GraphicsObjects>;
    /// Tells the backend which game step the pictures from now on belong to.
    fn begin_game_step(&self, step: u64);
    /// Waits until everything handed to Metal is done. Called without the turn.
    fn finish(&self);
}

// --- hn-present ---

/// One line of the frame log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameRecord {
    pub number: u64,
    pub game_step: u64,
    pub turn: Duration,
    pub encode: Duration,
    pub gpu: Duration,
    /// Metal's `presentedTime` in seconds; 0 if the picture was never shown.
    pub presented_at: f64,
}

pub trait Presenter: Send + Sync {
    /// Shows a picture at the next free refresh. May wait for the screen, so never called with the turn.
    fn present(&self, frame: Frame) -> HostResult<()>;
    /// How long the GPU worked on the game's own drawing of picture `number`, told once Metal has said so: after
    /// `present`, and from the same thread. For the log only.
    fn drawn(&self, _number: u64, _gpu: Duration) {}
    /// The pictures whose fate is known since the last call, oldest first.
    fn take_log(&self) -> Vec<FrameRecord>;
}

// --- hn-audio ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioOutput {
    /// Keeps exact time and mixes, but plays nothing. For every hidden run.
    Silent,
    Speakers,
}

pub trait AudioHost: Send + Sync {
    /// `XAudio2Create`: the game address of a new `IXAudio2`.
    fn create_engine(&self, output: AudioOutput) -> HostResult<u64>;
    /// Longest and total time the turn was held for mixing since the last call.
    fn take_mix_time(&self) -> (Duration, Duration);
    /// Times the speakers ran out of sound since the last call.
    fn take_gaps(&self) -> u64;
}

// --- hn-input ---

/// `XINPUT_GAMEPAD`, bit for bit.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadState {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
}
const _: () = assert!(size_of::<PadState>() == 12);

pub trait InputHost: Send + Sync {
    /// The newest state of a player's controller, 0 to 3. `None` when there is none. Never waits.
    fn pad(&self, player: usize) -> Option<PadState>;
    /// Motor strengths, 0 to 65535.
    fn rumble(&self, player: usize, low: u16, high: u16);
}

// --- hn-mcc ---

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Title {
    Halo1,
    Halo2,
    /// Halo 2 Anniversary multiplayer.
    Groundhog,
    Halo3,
    Halo3Odst,
    HaloReach,
    Halo4,
}

/// What to play. Numbers are the engine's own, as in Halo Couch's catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchOptions {
    pub title: Title,
    /// 1 campaign, 2 multiplayer, 3 Forge and custom layouts.
    pub mode: i32,
    pub map: i32,
    pub players: u32,
    pub difficulty: i32,
    pub insertion: i32,
    pub mission: i32,
    /// Rule and layout files, relative to the game's folder.
    pub variant: Option<String>,
    pub layout: Option<String>,
    /// `None` takes the clock.
    pub seed: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatchState {
    /// 0 to 1.
    Loading(f32),
    Playing,
    /// The engine's own reason and words.
    Ended {
        reason: i32,
        message: String,
    },
}

/// The engine's own interface, version 70: the same for all seven engines.
pub trait MccHost: Send + Sync {
    /// Starts the engine's thread and returns. The start options are checked first.
    fn start(&self, options: &MatchOptions, graphics: GraphicsObjects) -> HostResult<()>;
    fn state(&self) -> MatchState;
    fn set_paused(&self, paused: bool);
    /// Asks the engine to end; [`state`](Self::state) tells when it has.
    fn request_exit(&self);
}
