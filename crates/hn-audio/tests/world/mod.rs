//! Stand-ins for the other parts of the app, and a small game made of host functions. Nothing here opens a device.
#![allow(dead_code)] // each user takes what it needs
use hn_abi::{
    GuestCtx, GuestFn, HostError, HostFunction, HostResult, ImageLoader, TurnScheduler, Win32Host,
    Xmm, call_guest, host_fn,
    image::ConvertedImage,
    memory::{HOST_FUNCTION_STEP, HOST_FUNCTIONS, LiveAllocation, MemoryRange, Protection},
    services::{FiberId, ThreadId, ThreadStart},
};
use hn_audio::{AudioServices, XAUDIO2_9REDIST};
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    cell::Cell,
    collections::HashMap,
    path::Path,
    ptr::NonNull,
    sync::{
        Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU32, Ordering::*},
    },
    thread::JoinHandle,
    time::Duration,
};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- turns ---

#[derive(Default)]
pub struct Turns {
    /// A one-shot competing operation while the caller is outside the turn.
    pub on_leave: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    taken: Mutex<bool>,
    free: Condvar,
    threads: Mutex<HashMap<u32, JoinHandle<u32>>>,
    next: AtomicU32,
    world: OnceLock<World>,
}
thread_local! {
    static HOLDS: Cell<bool> = const { Cell::new(false) };
    static ME: Cell<u32> = const { Cell::new(0) };
}
struct Moved(ThreadStart);
// SAFETY: numbers and a function.
unsafe impl Send for Moved {}

impl TurnScheduler for Turns {
    fn enter(&self) {
        assert!(!HOLDS.get(), "the turn taken twice");
        let mut taken = lock(&self.taken);
        while *taken {
            taken = self.free.wait(taken).unwrap();
        }
        *taken = true;
        HOLDS.set(true);
    }
    fn leave(&self) {
        assert!(HOLDS.get(), "no turn to give up");
        HOLDS.set(false);
        *lock(&self.taken) = false;
        self.free.notify_one();
        let work = lock(&self.on_leave).take();
        if let Some(work) = work {
            work();
        }
    }
    fn holds_turn(&self) -> bool {
        HOLDS.get()
    }
    fn give_way(&self) {
        self.leave();
        std::thread::yield_now();
        self.enter();
    }
    fn spawn(&self, start: ThreadStart) -> HostResult<ThreadId> {
        let id = self.next.fetch_add(1, Relaxed) + 1;
        let start = Moved(start);
        let world = *self.world.get().expect("a world");
        let thread = std::thread::spawn(move || {
            let start = { start }.0;
            // SAFETY: only the thread's own class.
            unsafe {
                libc::pthread_set_qos_class_self_np(
                    libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
                    0,
                )
            };
            ME.set(id);
            world.on_this_thread();
            world.turns.enter();
            let mut game = Game::with_stack(start.stack_size as usize);
            // SAFETY: its own registers and stack.
            let code = unsafe { call_guest(game.ctx(), start.entry, &[start.argument]) as u32 };
            world.turns.leave();
            code
        });
        lock(&self.threads).insert(id, thread);
        Ok(ThreadId(id))
    }
    fn resume(&self, _: ThreadId) -> HostResult<()> {
        Ok(())
    }
    fn join(&self, thread: ThreadId, _: Option<Duration>) -> Option<u32> {
        let handle = lock(&self.threads).remove(&thread.0)?;
        self.leave();
        let code = handle.join().ok();
        self.enter();
        code
    }
    fn current_thread(&self) -> ThreadId {
        ThreadId(ME.get())
    }
    fn set_priority(&self, _: ThreadId, _: i32) {}
    fn priority(&self, _: ThreadId) -> i32 {
        0
    }
    fn convert_thread_to_fiber(&self, _: u64) -> HostResult<FiberId> {
        Err(HostError("no fibers here".into()))
    }
    fn convert_fiber_to_thread(&self) -> HostResult<()> {
        Err(HostError("no fibers here".into()))
    }
    fn create_fiber(&self, _: ThreadStart) -> HostResult<FiberId> {
        Err(HostError("no fibers here".into()))
    }
    fn switch_to_fiber(&self, _: FiberId) {}
    fn delete_fiber(&self, _: FiberId) {}
}

// --- functions by address ---

#[derive(Default)]
pub struct Images(Mutex<Vec<HostFunction>>);
impl ImageLoader for Images {
    fn load(
        &self,
        _: &'static ConvertedImage,
        _: &Path,
        _: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        Err(HostError("no images here".into()))
    }
    fn function_at(&self, target: u64) -> Option<GuestFn> {
        let place = target.checked_sub(HOST_FUNCTIONS.start)? / HOST_FUNCTION_STEP;
        lock(&self.0).get(place as usize).map(|f| f.call)
    }
    fn address_of(&self, function: &HostFunction) -> u64 {
        let mut all = lock(&self.0);
        let same =
            |f: &HostFunction| f.name == function.name && f.call as usize == function.call as usize;
        let place = all.iter().position(same).unwrap_or_else(|| {
            all.push(*function);
            all.len() - 1
        });
        HOST_FUNCTIONS.start + place as u64 * HOST_FUNCTION_STEP
    }
    fn export(&self, _: u64, _: &str) -> Option<u64> {
        None
    }
    fn create_thread_environment(&self, _: MemoryRange) -> HostResult<NonNull<u8>> {
        Err(HostError("none here".into()))
    }
    unsafe fn free_thread_environment(&self, _: NonNull<u8>) {}
}

// --- game memory ---

#[derive(Default)]
pub struct Windows {
    live: Mutex<HashMap<u64, u64>>,
}
const PAGE: usize = 1 << 14;
fn layout(size: u64) -> Layout {
    Layout::from_size_align(size as usize, PAGE).unwrap()
}
impl Win32Host for Windows {
    fn function(&self, _: &str, name: &str) -> Option<HostFunction> {
        (name == "CoTaskMemFree").then_some(HostFunction {
            dll: "ole32.dll",
            name: "CoTaskMemFree",
            call: CoTaskMemFree,
            finished: true,
        })
    }
    fn allocate(&self, _: Option<u64>, size: u64, _: Protection) -> HostResult<MemoryRange> {
        // SAFETY: never of size 0.
        let address = unsafe { alloc_zeroed(layout(size)) } as u64;
        lock(&self.live).insert(address, size);
        Ok(MemoryRange { address, size })
    }
    fn free(&self, address: u64) -> HostResult<()> {
        let Some(size) = lock(&self.live).remove(&address) else {
            return Err(HostError(format!("{address:#x} is not in use")));
        };
        // SAFETY: from `allocate`, with this size.
        unsafe { dealloc(address as *mut u8, layout(size)) };
        Ok(())
    }
    fn protect(&self, _: MemoryRange, _: Protection) -> HostResult<()> {
        Ok(())
    }
    fn live_allocations(&self, _: &mut dyn FnMut(LiveAllocation)) {}
}
host_fn! {
    fn CoTaskMemFree(at: u64) { SERVICES_WINDOWS.with(|w| w.get().unwrap().free(at).unwrap()); }
}
thread_local! {
    static SERVICES_WINDOWS: Cell<Option<&'static Windows>> = const { Cell::new(None) };
}

/// One world for each test, so that each can count what it leaves behind.
#[derive(Clone, Copy)]
pub struct World {
    pub turns: &'static Turns,
    pub images: &'static Images,
    pub windows: &'static Windows,
}
impl World {
    pub fn new() -> Self {
        let world = Self {
            turns: Box::leak(Box::default()),
            images: Box::leak(Box::default()),
            windows: Box::leak(Box::default()),
        };
        assert!(world.turns.world.set(world).is_ok());
        world.on_this_thread();
        world
    }
    pub fn services(&self) -> AudioServices {
        AudioServices {
            turns: self.turns,
            images: self.images,
            windows: self.windows,
        }
    }
    /// Pieces of game memory in use.
    pub fn live(&self) -> usize {
        lock(&self.windows.live).len()
    }
    pub fn table(&self, functions: &[HostFunction]) -> Vec<u64> {
        functions
            .iter()
            .map(|f| self.images.address_of(f))
            .collect()
    }
}

// --- the game ---

/// Registers and a stack: what a game thread has.
pub struct Game {
    pub ctx: Box<GuestCtx>,
    stack: Vec<u64>,
}
impl Game {
    pub fn with_stack(bytes: usize) -> Self {
        let mut stack = vec![0u64; bytes / 8];
        let mut ctx = Box::new(GuestCtx::new());
        ctx.rsp = (stack.as_mut_ptr() as u64 + bytes as u64 - 256) & !15;
        Self { ctx, stack }
    }
    pub fn new() -> Self {
        Self::with_stack(1 << 20)
    }
    pub fn ctx(&mut self) -> *mut GuestCtx {
        &raw mut *self.ctx
    }

    /// Calls a method as converted code does: through the object's table, with arguments by position.
    pub fn call(&mut self, world: &World, object: u64, slot: u64, args: &[u64]) -> u32 {
        let mut all = vec![object];
        all.extend(args);
        // SAFETY: a live object with a table.
        let target = unsafe { *((*(object as *const u64) + 8 * slot) as *const u64) };
        let function = world.images.function_at(target).expect("a method");
        let before = self.ctx.rsp;
        // SAFETY: our own registers and stack.
        let result = unsafe { call_guest(self.ctx(), function, &all) } as u32;
        assert_eq!(self.ctx.rsp, before);
        result
    }
    /// The same with a float as the first argument after the object.
    pub fn call_float(&mut self, world: &World, object: u64, slot: u64, value: f32) -> u32 {
        self.ctx.xmm[1] = Xmm::from_f32(value);
        self.call(world, object, slot, &[0, 0])
    }
    pub fn export(&mut self, name: &str, args: &[u64]) -> u32 {
        let function = XAUDIO2_9REDIST
            .iter()
            .find(|f| f.name == name)
            .expect("an export");
        // SAFETY: as above.
        unsafe { call_guest(self.ctx(), function.call, args) as u32 }
    }
}

pub fn at<T: ?Sized>(value: &T) -> u64 {
    (&raw const *value).cast::<u8>() as u64
}

/// Places in the method tables.
pub mod slot {
    pub const RELEASE: u64 = 2;
    pub const REGISTER: u64 = 3;
    pub const SOURCE: u64 = 5;
    pub const SUBMIX: u64 = 6;
    pub const MASTER: u64 = 7;
    pub const START_ENGINE: u64 = 8;
    pub const STOP_ENGINE: u64 = 9;
    pub const COMMIT: u64 = 10;
    pub const DETAILS: u64 = 0;
    pub const SET_SENDS: u64 = 1;
    pub const SET_EFFECTS: u64 = 2;
    pub const SET_PARAMETERS: u64 = 6;
    pub const SET_FILTER: u64 = 8;
    pub const SET_VOLUME: u64 = 12;
    pub const SET_CHANNELS: u64 = 14;
    pub const SET_LEVELS: u64 = 16;
    pub const DESTROY: u64 = 18;
    pub const START: u64 = 19;
    pub const MASK: u64 = 19;
    pub const STOP: u64 = 20;
    pub const SUBMIT: u64 = 21;
    pub const FLUSH: u64 = 22;
    pub const EXIT_LOOP: u64 = 24;
    pub const STATE: u64 = 25;
    pub const SET_RATIO: u64 = 26;
}

/// `WAVEFORMATEX`: 1 whole numbers, 3 floats.
pub fn format(tag: u16, channels: u16, rate: u32, bits: u16) -> [u16; 9] {
    let block = channels * bits / 8;
    let bytes = rate * u32::from(block);
    let half = |v: u32| [v as u16, (v >> 16) as u16];
    let ([r0, r1], [b0, b1]) = (half(rate), half(bytes));
    [tag, channels, r0, r1, b0, b1, block, bits, 0]
}

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct Buffer {
    pub flags: u32,
    pub bytes: u32,
    pub data: u64,
    pub play_begin: u32,
    pub play_length: u32,
    pub loop_begin: u32,
    pub loop_length: u32,
    pub loop_count: u32,
    pub context: u64,
}
impl Buffer {
    pub fn new<T>(sound: &[T], context: u64) -> Self {
        Self {
            bytes: size_of_val(sound) as u32,
            data: at(sound),
            context,
            ..Self::default()
        }
    }
}

/// `XAUDIO2_VOICE_SENDS` with its list.
pub struct Sends {
    list: Vec<[u32; 3]>,
    head: [u32; 3],
}
impl Sends {
    pub fn to(voices: &[(u32, u64)]) -> Box<Self> {
        let list = voices
            .iter()
            .map(|&(flags, v)| [flags, v as u32, (v >> 32) as u32])
            .collect();
        let mut sends = Box::new(Self {
            list,
            head: [voices.len() as u32, 0, 0],
        });
        let list = sends.list.as_ptr() as u64;
        (sends.head[1], sends.head[2]) = (list as u32, (list >> 32) as u32);
        sends
    }
    pub fn at(&self) -> u64 {
        at(&self.head)
    }
}

/// `XAUDIO2_EFFECT_CHAIN` with its list of object, first state, channels out.
pub struct Chain {
    _list: Vec<u64>,
    head: [u32; 3],
}
impl Chain {
    pub fn of(effects: &[(u64, u32, u32)]) -> Box<Self> {
        let list: Vec<u64> = effects
            .iter()
            .flat_map(|&(object, on, channels)| [object, u64::from(on) | u64::from(channels) << 32])
            .collect();
        let place = list.as_ptr() as u64;
        let head = [effects.len() as u32, place as u32, (place >> 32) as u32];
        Box::new(Self { _list: list, head })
    }
    pub fn at(&self) -> u64 {
        at(&self.head)
    }
}

/// What a callback object was told: method, argument, time.
pub type Told = (u8, u64, u64);
type Then = Box<dyn FnMut(*mut GuestCtx, Told) + Send>;

/// An object with the methods of `IXAudio2VoiceCallback` or `IXAudio2EngineCallback`.
#[repr(C)]
pub struct Listener {
    table: *const u64,
    told: Mutex<Vec<Told>>,
    clock: fn() -> u64,
    then: Mutex<Option<Then>>,
}
// SAFETY: the table never changes.
unsafe impl Send for Listener {}
// SAFETY: as above.
unsafe impl Sync for Listener {}

macro_rules! listener_methods {
    ($($number:literal $name:ident),*) => {
        $(host_fn! {
            fn $name[ctx](this: u64, argument: u64) {
                // SAFETY: a leaked `Listener`.
                let listener = unsafe { &*(this as *const Listener) };
                let told = ($number, if $number == 1 || $number == 2 { 0 } else { argument }, (listener.clock)());
                lock(&listener.told).push(told);
                if let Some(then) = &mut *lock(&listener.then) {
                    then(ctx, told);
                }
            }
        })*
        const LISTENER: &[HostFunction] =
            &[$(HostFunction { dll: "game", name: stringify!($name), call: $name, finished: true }),*];
    };
}
listener_methods!(0 told_0, 1 told_1, 2 told_2, 3 told_3, 4 told_4, 5 told_5, 6 told_6);
pub const PASS_START: u8 = 0;
pub const STREAM_END: u8 = 2;
pub const BUFFER_START: u8 = 3;
pub const BUFFER_END: u8 = 4;
pub const LOOP_END: u8 = 5;

impl Listener {
    pub fn new(world: &World, clock: fn() -> u64) -> &'static Self {
        let table = Box::leak(world.table(LISTENER).into_boxed_slice()).as_ptr();
        Box::leak(Box::new(Self {
            table,
            told: Mutex::default(),
            clock,
            then: Mutex::default(),
        }))
    }
    pub fn then(&self, then: impl FnMut(*mut GuestCtx, Told) + Send + 'static) {
        *lock(&self.then) = Some(Box::new(then));
    }
    /// Everything but the starts and ends of passes, without times.
    pub fn take(&self) -> Vec<(u8, u64)> {
        self.take_all()
            .into_iter()
            .filter(|t| t.0 > 1)
            .map(|t| (t.0, t.1))
            .collect()
    }
    pub fn take_all(&self) -> Vec<Told> {
        std::mem::take(&mut lock(&self.told))
    }
}

/// An effect object laid out as Halo 3's own: `IXAPO` first, `IXAPOParameters` 0x30 behind it, and the sound worked on
/// where it is. Its `Process` calls a "Waves" function through a pointer, as the game does.
#[repr(C)]
pub struct Effect {
    table: *const u64,
    refs: AtomicU32,
    pub locked: AtomicU32,
    /// Frames and channels it was locked for.
    pub shape: [AtomicU32; 2],
    pub processed: AtomicU32,
    pub gain: AtomicU32,
    waves: u64,
    pub errors: AtomicU32,
    parameters_table: *const u64,
}
const PARAMETERS: u64 = 0x30;
const _: () = assert!(std::mem::offset_of!(Effect, parameters_table) == PARAMETERS as usize);

fn effect(this: u64) -> &'static Effect {
    // SAFETY: a leaked `Effect`.
    unsafe { &*(this as *const Effect) }
}
// SAFETY: for all of these: the mixer passes what `IXAPO` asks for.
host_fn! {
    fn x_query(this: u64, id: u64, out: u64) -> u32 {
        let wanted: [u8; 16] = unsafe { (id as *const [u8; 16]).read_unaligned() };
        let found = match wanted[..4] {
            [0x84, 0xb9, 0x10, 0xa4] => this,
            [0x66, 0x5c, 0xd9, 0x26] => this + PARAMETERS,
            _ => 0,
        };
        if found != 0 { effect(this).refs.fetch_add(1, Relaxed); }
        unsafe { (out as *mut u64).write_unaligned(found) };
        if found == 0 { 0x8000_4002 } else { 0 }
    }
}
host_fn! { fn x_release(this: u64) -> u32 { effect(this).refs.fetch_sub(1, Relaxed) - 1 } }
host_fn! { fn x_parameters_release(this: u64) -> u32 { effect(this - PARAMETERS).refs.fetch_sub(1, Relaxed) - 1 } }
host_fn! {
    fn x_properties(_this: u64, out: u64) -> u32 {
        let memory = SERVICES_WINDOWS.with(|w| w.get().unwrap().allocate(None, 0x42c, Protection::ReadWrite)).unwrap();
        unsafe {
            ((memory.address + 0x418) as *mut u32).write(0x1f);
            (out as *mut u64).write_unaligned(memory.address);
        }
        0
    }
}
host_fn! {
    fn x_lock(this: u64, inputs: u32, input: u64, outputs: u32, output: u64) -> u32 {
        let e = effect(this);
        let read = |at: u64| unsafe { ((at as *const u64).read_unaligned(), ((at + 8) as *const u32).read_unaligned()) };
        let ((format, frames), (format_out, _)) = (read(input), read(output));
        let format = unsafe { (format as *const [u16; 20]).read_unaligned() };
        let format_out = unsafe { (format_out as *const [u16; 20]).read_unaligned() };
        // Float in the long form of a format.
        let good = format[0] == 0xfffe && format[7] == 32 && format[12] == 3 && format == format_out;
        if inputs != 1 || outputs != 1 || !good { return 0x8897_0001; }
        e.shape[0].store(frames, Relaxed);
        e.shape[1].store(format[1].into(), Relaxed);
        e.locked.fetch_add(1, Relaxed);
        0
    }
}
host_fn! { fn x_unlock(this: u64) { effect(this).locked.fetch_sub(1, Relaxed); } }
host_fn! {
    fn x_process[ctx](this: u64, _inputs: u32, input: u64, _outputs: u32, output: u64, enabled: u32) {
        let e = effect(this);
        let read = |at: u64| unsafe { ((at as *const u64).read_unaligned(), ((at + 8) as *const [u32; 2]).read_unaligned()) };
        let ((buffer, [valid, frames]), (buffer_out, _)) = (read(input), read(output));
        let fits = buffer == buffer_out && frames <= e.shape[0].load(Relaxed) && e.locked.load(Relaxed) == 1;
        e.errors.fetch_add(u32::from(!fits), Relaxed);
        e.processed.fetch_add(1, Relaxed);
        if enabled != 0 && valid != 0 {
            let samples = u64::from(frames * e.shape[1].load(Relaxed));
            let world = CONVERTED.with(|c| c.get().unwrap());
            // SAFETY: the mixer's registers.
            unsafe { call_guest(ctx, world.function_at(e.waves).unwrap(), &[this, buffer, samples]) };
        }
        unsafe { ((output + 8) as *mut u32).write_unaligned(valid) };
    }
}
host_fn! {
    fn x_set(this: u64, settings: u64, bytes: u32) {
        let e = effect(this - PARAMETERS);
        e.errors.fetch_add(u32::from(bytes != 4), Relaxed);
        e.gain.store(unsafe { (settings as *const u32).read_unaligned() }, Relaxed);
    }
}
host_fn! {
    fn WavesFX_Process(handle: u64, sound: u64, samples: u64) -> u32 {
        let gain = f32::from_bits(effect(handle).gain.load(Relaxed));
        let sound = unsafe { std::slice::from_raw_parts_mut(sound as *mut f32, samples as usize) };
        sound.iter_mut().for_each(|s| *s *= gain);
        0
    }
}
host_fn! { fn x_unused() { panic!("a method of the effect that nobody should call") } }

thread_local! {
    static CONVERTED: Cell<Option<&'static Images>> = const { Cell::new(None) };
}

impl Effect {
    pub fn new(world: &World, gain: f32) -> &'static Self {
        let f = |name, call: GuestFn| HostFunction {
            dll: "game",
            name,
            call,
            finished: true,
        };
        let unused = f("x_unused", x_unused);
        let ixapo = [
            f("x_query", x_query),
            unused,
            f("x_release", x_release),
            f("x_properties", x_properties),
            unused,
            unused,
            unused,
            unused,
            f("x_lock", x_lock),
            f("x_unlock", x_unlock),
            f("x_process", x_process),
            unused,
            unused,
        ];
        let parameters = [
            unused,
            unused,
            f("x_parameters_release", x_parameters_release),
            f("x_set", x_set),
            unused,
        ];
        let table = |t: &[HostFunction]| Box::leak(world.table(t).into_boxed_slice()).as_ptr();
        Box::leak(Box::new(Self {
            table: table(&ixapo),
            refs: AtomicU32::new(1),
            locked: AtomicU32::new(0),
            shape: Default::default(),
            processed: AtomicU32::new(0),
            waves: world
                .images
                .address_of(&f("WavesFX_Process", WavesFX_Process)),
            parameters_table: table(&parameters),
            gain: AtomicU32::new(gain.to_bits()),
            errors: AtomicU32::new(0),
        }))
    }
    pub fn refs(&self) -> u32 {
        self.refs.load(Relaxed)
    }
}

impl World {
    /// The stand-ins above find their world through the thread.
    pub fn on_this_thread(&self) {
        CONVERTED.set(Some(self.images));
        SERVICES_WINDOWS.set(Some(self.windows));
    }
}

/// A game with an engine whose passes the test takes one by one, and a last voice.
pub struct Rig {
    pub world: World,
    pub game: Game,
    pub host: hn_audio::XAudioHost,
    pub offline: hn_audio::Offline,
    pub engine: u64,
    pub master: u64,
    pub channels: usize,
}
impl Rig {
    pub fn new(channels: u32) -> Self {
        let world = World::new();
        world.turns.enter();
        let host = hn_audio::XAudioHost::new(world.services());
        let offline = host.create_offline().unwrap();
        let engine = offline.address();
        let mut rig = Self {
            world,
            game: Game::new(),
            host,
            offline,
            engine,
            master: 0,
            channels: channels as usize,
        };
        rig.master = rig
            .make(slot::MASTER, &[channels.into(), 48_000, 0, 0, 0, 0])
            .unwrap();
        rig
    }
    /// Makes a voice: its address, or the error.
    pub fn make(&mut self, kind: u64, args: &[u64]) -> Result<u64, u32> {
        let mut voice = 7u64;
        let mut all = vec![(&raw mut voice) as u64];
        all.extend(args);
        match self.game.call(&self.world, self.engine, kind, &all) {
            0 => Ok(voice),
            error => Err(error),
        }
    }
    /// A source voice for sounds up to twice as fast.
    pub fn source(
        &mut self,
        format: &[u16; 9],
        callback: Option<&Listener>,
        sends: u64,
        effects: u64,
    ) -> u64 {
        let callback = callback.map_or(0, at);
        self.make(
            slot::SOURCE,
            &[
                at(format),
                0,
                2.0f32.to_bits().into(),
                callback,
                sends,
                effects,
            ],
        )
        .unwrap()
    }
    pub fn submix(
        &mut self,
        channels: u32,
        rate: u32,
        stage: u32,
        sends: u64,
        effects: u64,
    ) -> Result<u64, u32> {
        self.make(
            slot::SUBMIX,
            &[
                channels.into(),
                rate.into(),
                0,
                stage.into(),
                sends,
                effects,
            ],
        )
    }
    #[track_caller]
    pub fn ok(&mut self, object: u64, slot: u64, args: &[u64]) {
        assert_eq!(
            self.game.call(&self.world, object, slot, args),
            0,
            "method {slot}"
        );
    }
    pub fn err(&mut self, object: u64, slot: u64, args: &[u64]) -> u32 {
        self.game.call(&self.world, object, slot, args)
    }
    #[track_caller]
    pub fn submit(&mut self, voice: u64, buffer: &Buffer) {
        self.ok(voice, slot::SUBMIT, &[at(buffer), 0]);
    }
    #[track_caller]
    pub fn volume(&mut self, voice: u64, volume: f32) {
        assert_eq!(
            self.game
                .call_float(&self.world, voice, slot::SET_VOLUME, volume),
            0
        );
    }
    #[track_caller]
    pub fn ratio(&mut self, voice: u64, ratio: f32) {
        assert_eq!(
            self.game
                .call_float(&self.world, voice, slot::SET_RATIO, ratio),
            0
        );
    }
    /// Context of the current buffer, buffers waiting, frames played.
    pub fn state(&mut self, voice: u64) -> (u64, u32, u64) {
        let mut state = [0u32; 5];
        self.game.call(
            &self.world,
            voice,
            slot::STATE,
            &[(&raw mut state) as u64, 0],
        );
        let long = |n: usize| u64::from(state[n]) | u64::from(state[n + 1]) << 32;
        (long(0), state[2], long(3))
    }
    /// The next passes, all channels of a frame together.
    pub fn passes(&mut self, count: usize) -> Vec<f32> {
        let mut all = Vec::new();
        for _ in 0..count {
            // SAFETY: this thread's registers, and it has the turn.
            all.extend(unsafe { self.offline.pass(self.game.ctx()) }.expect("a pass"));
        }
        all
    }
    /// One channel of them.
    pub fn channel(&mut self, count: usize, channel: usize) -> Vec<f32> {
        let channels = self.channels;
        self.passes(count)
            .into_iter()
            .skip(channel)
            .step_by(channels)
            .collect()
    }
    /// Nanoseconds of the turn, and in the game's effects, over all passes so far.
    pub fn offline_report(&self) -> (u128, u128) {
        let report = self.host.take_turn_report();
        (
            report.turn.total.as_nanos(),
            report.effects.total.as_nanos(),
        )
    }
    pub fn host_gaps(&self) -> u64 {
        hn_abi::AudioHost::take_gaps(&self.host)
    }
    /// `CreateAudioReverb`, for the one installed world of a test program.
    pub fn reverb(&mut self) -> u64 {
        let _ = hn_audio::XAudioHost::new(self.world.services())
            .install(hn_abi::services::AudioOutput::Silent);
        let mut reverb = 0u64;
        assert_eq!(self.game.export("#2", &[(&raw mut reverb) as u64]), 0);
        reverb
    }
    /// Ends everything and counts what is left.
    #[track_caller]
    pub fn finish(mut self) {
        assert_eq!(self.err(self.engine, slot::RELEASE, &[]), 0);
        assert_eq!(
            (self.world.live(), self.offline.others()),
            (0, 0),
            "something is left behind"
        );
        self.world.turns.leave();
    }
}

pub fn sine(hertz: f64, level: f64, rate: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| ((n as f64 * hertz / rate * std::f64::consts::TAU).sin() * level) as f32)
        .collect()
}

/// `XAUDIO2FX_REVERB_PARAMETERS` with the usual values and this decay time.
pub fn reverb_settings(decay: f32) -> [u8; 57] {
    let mut b = [0; 57];
    b[..4].copy_from_slice(&100.0f32.to_le_bytes());
    b[4] = 5;
    b[8..21].copy_from_slice(&[5, 5, 5, 6, 6, 27, 27, 8, 8, 8, 4, 8, 4]);
    for (n, v) in [5000.0f32, 0.0, 0.0, 0.0, 0.0, decay, 100.0, 100.0]
        .into_iter()
        .enumerate()
    {
        b[21 + 4 * n..][..4].copy_from_slice(&v.to_le_bytes());
    }
    b
}
