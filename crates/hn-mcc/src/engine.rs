//! Calls into an engine: its three exported functions and the objects they make, by place in their tables.
use hn_abi::{
    GuestCtx, HostError, HostResult, ImageLoader, TurnScheduler, call_guest, host_fn, loud_stop,
    services::{ThreadStart, Title},
};

/// The version of the interface that every engine of this release answers with.
const VERSION: u32 = 70;
const STACK: u64 = 16 << 20;

/// An engine that is loaded, as seen from one game thread.
#[derive(Clone, Copy)]
pub struct Engine<'a> {
    ctx: *mut GuestCtx,
    images: &'a dyn ImageLoader,
    base: u64,
}

impl<'a> Engine<'a> {
    /// # Safety
    /// `ctx` belongs to this thread, has a game stack with room, and stays valid as long as the result is used. The
    /// thread holds the turn whenever it calls something. `base` is a loaded engine whose start-up code has run.
    pub unsafe fn new(ctx: *mut GuestCtx, images: &'a dyn ImageLoader, base: u64) -> Self {
        Self { ctx, images, base }
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    pub(crate) fn call(&self, target: u64, args: &[u64]) -> u64 {
        let Some(function) = self.images.function_at(target) else {
            loud_stop(&format!(
                "unknown call target {target:#x}, called by the match host"
            ))
        };
        // SAFETY: the promises made to `new`; each caller here passes what version 70 asks for.
        unsafe { call_guest(self.ctx, function, args) }
    }

    fn export(&self, name: &str) -> HostResult<u64> {
        let missing = || HostError(format!("the engine has no function {name}"));
        self.images.export(self.base, name).ok_or_else(missing)
    }

    fn construct(&self, name: &str) -> HostResult<Object<'a>> {
        let mut address = 0u64;
        let version = self.call(self.export(name)?, &[&raw mut address as u64]) as u32;
        if version != VERSION || address == 0 {
            return Err(HostError(format!(
                "{name}: interface version {version} instead of {VERSION}"
            )));
        }
        Ok(self.object(address))
    }

    /// `IDataAccess`, which reads rule and layout files.
    pub fn data_access(&self) -> HostResult<Object<'a>> {
        // Three texts of 85 letters: the languages of the text, the voices and the menus.
        let mut languages = [[0u16; 85]; 3];
        for row in &mut languages {
            for (slot, unit) in row.iter_mut().zip("en-US".encode_utf16()) {
                *slot = unit;
            }
        }
        self.call(
            self.export("SetLibrarySettings")?,
            &[languages.as_ptr() as u64],
        );
        self.construct("CreateDataAccess")
    }

    /// `IGameEngine`, which plays.
    pub fn game_engine(&self) -> HostResult<Object<'a>> {
        self.construct("CreateGameEngine")
    }

    pub(crate) fn object(&self, address: u64) -> Object<'a> {
        Object {
            engine: *self,
            address,
        }
    }
}

/// An object of the engine, or of the graphics layer: its first word leads to a table of functions.
#[derive(Clone, Copy)]
pub struct Object<'a> {
    engine: Engine<'a>,
    pub address: u64,
}

impl Object<'_> {
    pub(crate) fn exists(&self) -> bool {
        self.address != 0
    }

    /// Calls entry `slot`, with the object itself as the first argument.
    pub(crate) fn method(&self, slot: u64, args: &[u64]) -> u64 {
        if !self.exists() {
            loud_stop(&format!("missing engine object for entry {slot}"));
        }
        // SAFETY: the engine or the graphics layer made this object.
        let target = unsafe {
            let table = (self.address as *const u64).read();
            ((table + 8 * slot) as *const u64).read()
        };
        let mut all = [0; 8];
        all[0] = self.address;
        all[1..=args.len()].copy_from_slice(args);
        self.engine.call(target, &all[..=args.len()])
    }

    // --- IDataAccess ---

    /// A rule file or a layout file. The result has address 0 if the engine refuses it.
    pub(crate) fn parse(&self, data: &[u8], layout: bool) -> Self {
        let slot = if layout { 1 } else { 4 };
        self.made(self.method(slot, &[data.as_ptr() as u64, data.len() as u64]))
    }

    /// The layout a map comes with.
    pub(crate) fn default_layout(&self, map: &[u8; 16]) -> Self {
        self.made(self.method(2, &[map.as_ptr() as u64]))
    }

    fn made(&self, address: u64) -> Self {
        self.engine.object(address)
    }

    // --- A rule file or a layout ---

    pub(crate) fn release(&self) {
        self.method(0, &[]);
    }
    pub(crate) fn name(&self) -> String {
        field(self.method(1, &[]))
    }
    pub(crate) fn description(&self) -> String {
        field(self.method(3, &[]))
    }
    /// Puts it into the start options.
    pub(crate) fn write_to(&self, block: *mut u8) {
        self.method(7, &[block as u64]);
    }
    /// A layout as the bytes of a file.
    pub(crate) fn serialized(&self) -> Option<Vec<u8>> {
        let (mut data, mut length) = (0u64, 0u32);
        let written = self.method(8, &[&raw mut data as u64, &raw mut length as u64]) as u8;
        if written == 0 || data == 0 || !(64..=(4 << 20)).contains(&length) {
            return None;
        }
        // SAFETY: the engine says that it wrote this many bytes there.
        Some(unsafe { std::slice::from_raw_parts(data as *const u8, length as usize) }.to_vec())
    }
    /// The number of the map a layout belongs to.
    pub(crate) fn map(&self) -> Option<i32> {
        let id = self.method(13, &[]);
        // SAFETY: null or the engine's own map number.
        (id != 0).then(|| unsafe { (id as *const i32).read_unaligned() })
    }

    // --- IGameEngine ---

    pub(crate) fn bind_graphics(&self, device: u64, context: u64, chain: u64) {
        self.method(1, &[device, context, chain, 0]);
    }
    /// The handle of the engine's thread.
    pub(crate) fn start(&self, host: u64, block: *mut u8) -> u64 {
        self.method(2, &[host, block as u64])
    }
    pub(crate) fn send(&self, verb: Verb) {
        self.method(3, &[verb as u64, 0]);
    }
    /// The engine's own word for its mission scripts: a checkpoint at once, also in the middle of a fight.
    pub(crate) fn make_checkpoint(&self, title: Title) {
        let words = match title {
            Title::Halo1 => c"HS: game_save_totally_unsafe",
            _ => c"HS: game_save_immediate",
        };
        self.method(9, &[words.as_ptr() as u64]);
    }
}

/// What an engine can be told while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Pause = 0,
    Resume = 1,
    /// Hands the Forge layout to the host.
    SaveLayout = 11,
    Leave = 13,
}

/// At most 1,024 letters, with a space for every control character, so that it fits one field of a table.
fn field(text: u64) -> String {
    if text == 0 {
        return String::new();
    }
    let at = text as *const u16;
    // SAFETY: a text of the engine, read up to its end.
    let units = (0..1024)
        .map(|n| unsafe { at.add(n).read_unaligned() })
        .take_while(|&unit| unit != 0);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .map(|c| if c < ' ' { ' ' } else { c })
        .collect()
}

type Work = Box<dyn FnOnce(*mut GuestCtx) + Send>;

host_fn! {
    /// The start of every thread the match host makes.
    fn mcc_thread[ctx](work: *mut Work) -> u32 {
        // SAFETY: made by `spawn` below, for this thread alone.
        let work = unsafe { Box::from_raw(work) };
        work(ctx);
        0
    }
}

/// Runs `work` on a new game thread, which holds the turn whenever `work` does not give it up.
pub(crate) fn spawn(
    turns: &'static dyn TurnScheduler,
    work: impl FnOnce(*mut GuestCtx) + Send + 'static,
) -> HostResult<hn_abi::services::ThreadId> {
    let work: Work = Box::new(move |ctx| {
        // Whether a new thread already has the turn is the scheduler's business.
        let take = !turns.holds_turn();
        if take {
            turns.enter();
        }
        work(ctx);
        if take {
            turns.leave();
        }
    });
    let argument = Box::into_raw(Box::new(work));
    let start = ThreadStart {
        entry: mcc_thread,
        argument: argument as u64,
        stack_size: STACK,
        priority: 0,
        suspended: false,
    };
    turns.spawn(start).inspect_err(|_| {
        // SAFETY: no thread was made, so nobody else has it.
        drop(unsafe { Box::from_raw(argument) });
    })
}

/// Runs `work` on a new game thread and waits for its result. Not for a thread that holds the turn.
pub fn on_game_thread<T: Send + 'static>(
    turns: &'static dyn TurnScheduler,
    work: impl FnOnce(*mut GuestCtx) -> T + Send + 'static,
) -> HostResult<T> {
    let (done, result) = std::sync::mpsc::channel();
    let thread = spawn(turns, move |ctx| {
        // Fails only if nobody waits any more.
        let _ = done.send(work(ctx));
    })?;
    turns.join(thread, None);
    result
        .try_recv()
        .map_err(|_| HostError("a game thread ended without a result".into()))
}
