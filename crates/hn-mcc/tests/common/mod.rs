//! A made-up engine and stand-ins for the other parts of the app. The engine keeps the rules of version 70 of the
//! interface, writes down every call, and is played by the ordinary `GuestFn` rules, on a thread of its own.
//! hn-h3's tests use this file too.
#![allow(dead_code)]
use hn_abi::{
    D3D11Backend, GuestCtx, GuestFn, HostFunction, HostResult, ImageLoader, InputHost, Presenter,
    ShaderArchive, TurnScheduler, Win32Host, call_guest, enter_guest, host_fn,
    image::ConvertedImage,
    memory::{LiveAllocation, MemoryRange, Protection},
    services::{FiberId, GraphicsObjects, PadState, ThreadId, ThreadStart, blocking},
};
use hn_mcc::{Folders, Parts};
use std::{
    alloc::{Layout, alloc_zeroed},
    cell::Cell,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::*},
    },
    time::Duration,
};

pub const BLOCK: usize = 0x2bf30;
pub const ENGINE: MemoryRange = MemoryRange {
    address: 0x5A00_0000_0000,
    size: 0x10_0000,
};
/// Pretend addresses of the made-up engine's functions.
const GAME_CODE: u64 = ENGINE.address + 0x1000;
const HOST_CODE: u64 = 0x5A01_0000_0000;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests of one program share the made-up engine, so they take turns.
pub fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let one = lock(&ONE);
    // Should something here go wrong, it ends with a message and an exit code, not with a crash report.
    hn_abi::install_fault_net();
    CALLS.lock().unwrap().clear();
    *lock(&SENT) = Vec::new();
    STUBBORN.store(false, Release);
    SILENT.store(false, Release);
    REFUSES.store(false, Release);
    LETTERS.store(false, Release);
    FINISHED.store(0, Release);
    one
}

// --- What a rule file and a layout mean to the made-up engine ---

/// # Safety
/// `block` is a whole block of start options.
pub unsafe fn write_rules(block: *mut u8, file: &[u8]) {
    unsafe {
        block.add(0x300).cast::<i32>().write(i32::from(file[0]));
        block
            .add(0x304)
            .copy_from_nonoverlapping(file.as_ptr(), file.len());
        if file.ends_with(b"overwrites") {
            // As Halo CE's and Halo 2's do.
            block.add(0xc).write_bytes(0xAA, 0x18);
        }
    }
}
/// # Safety
/// `block` is a whole block of start options.
pub unsafe fn write_layout(block: *mut u8, file: &[u8]) {
    unsafe {
        block
            .add(0x1d400)
            .copy_from_nonoverlapping(file.as_ptr(), file.len());
        block.add(BLOCK - 1).write(file[0]);
    }
}
/// A file of the engine starts with its kind or map; what begins with 255 is refused.
pub fn accepts(file: &[u8]) -> bool {
    file[0] != 255
}
pub fn map_layout(map: i32) -> Vec<u8> {
    let mut file = vec![map as u8];
    file.extend(
        b"the layout the map comes with, made up for this test and longer than sixty-four bytes",
    );
    file
}

// --- What happened ---

pub static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub static BLOCKS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
static SENT: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// The engine does not end when it is told to.
pub static STUBBORN: AtomicBool = AtomicBool::new(false);
/// The engine ends at once, without a picture or a word.
pub static SILENT: AtomicBool = AtomicBool::new(false);
/// The engine makes no thread.
pub static REFUSES: AtomicBool = AtomicBool::new(false);
/// The engine hands its layout over some pictures after it was asked for.
pub static SLOW: AtomicBool = AtomicBool::new(false);
/// The engine asks for letters before it plays.
pub static LETTERS: AtomicBool = AtomicBool::new(false);
pub static FINISHED: AtomicU32 = AtomicU32::new(0);
pub static PADS: Mutex<[PadState; 4]> = Mutex::new(
    [PadState {
        buttons: 0,
        left_trigger: 0,
        right_trigger: 0,
        left_x: 0,
        left_y: 0,
        right_x: 0,
        right_y: 0,
    }; 4],
);

pub fn call_log(what: impl Into<String>) {
    lock(&CALLS).push(what.into());
}
pub fn calls() -> Vec<String> {
    lock(&CALLS).clone()
}

// --- The made-up engine ---

/// An object of the engine: its table, then the file it was made from.
#[repr(C)]
struct Thing {
    table: *const u64,
    file: Vec<u8>,
    map: [i32; 4],
    title: Vec<u16>,
}

fn game_function(call: GuestFn) -> u64 {
    static ALL: Mutex<Vec<GuestFn>> = Mutex::new(Vec::new());
    let mut all = lock(&ALL);
    all.push(call);
    lock(&GAME).push(call);
    GAME_CODE + 16 * (all.len() as u64 - 1)
}
static GAME: Mutex<Vec<GuestFn>> = Mutex::new(Vec::new());
static HOST: Mutex<Vec<HostFunction>> = Mutex::new(Vec::new());

fn thing(entries: &[(usize, GuestFn)], file: &[u8]) -> u64 {
    let mut table = vec![0u64; 64];
    for &(slot, call) in entries {
        table[slot] = game_function(call);
    }
    let title = if file.is_empty() { "" } else { "a\ttitle é" };
    Box::leak(Box::new(Thing {
        table: table.leak().as_ptr(),
        file: file.to_vec(),
        map: [file.first().map_or(0, |&b| b.into()), 0, 0, 0],
        title: title.encode_utf16().chain([0]).collect(),
    })) as *const Thing as u64
}
fn file_of(this: u64) -> &'static [u8] {
    unsafe { &(*(this as *const Thing)).file }
}

const FILE: &[(usize, GuestFn)] = &[
    (0, release),
    (1, title),
    (3, title),
    (7, write),
    (8, serialize),
    (13, map),
];
const LAYOUT: &[(usize, GuestFn)] = &[
    (0, release),
    (1, title),
    (3, title),
    (7, write_layout_file),
    (8, serialize),
    (13, map),
];

host_fn! {
    fn settings(languages: *const [[u16; 85]; 3]) {
        let texts = unsafe { &*languages }.map(|row| String::from_utf16_lossy(&row).trim_end_matches('\0').to_string());
        call_log(format!("languages {}", texts.join(" ")));
    }
}
host_fn! {
    fn create_access(out: *mut u64) -> i32 {
        unsafe { out.write(thing(&[(1, parse_layout), (2, default_layout), (4, parse_rules)], b"")) };
        call_log("data access");
        70
    }
}
host_fn! {
    fn create_engine(out: *mut u64) -> i32 {
        unsafe { out.write(thing(&[(1, bind), (2, start), (3, send)], b"")) };
        call_log("engine");
        70
    }
}
fn parsed(what: &str, entries: &[(usize, GuestFn)], data: *const u8, len: u32) -> u64 {
    let file = unsafe { std::slice::from_raw_parts(data, len as usize) };
    call_log(format!("{what}, {len} bytes"));
    if accepts(file) {
        thing(entries, file)
    } else {
        0
    }
}
host_fn! { fn parse_rules(_this: u64, data: *const u8, len: u32) -> u64 { parsed("rules", FILE, data, len) } }
host_fn! { fn parse_layout(_this: u64, data: *const u8, len: u32) -> u64 { parsed("layout", LAYOUT, data, len) } }
host_fn! {
    fn default_layout(_this: u64, id: *const [u8; 16]) -> u64 {
        let id = unsafe { *id };
        call_log(format!("layout of map {id:02x?}"));
        thing(LAYOUT, &map_layout(id[0].into()))
    }
}
host_fn! { fn release(_this: u64) {} }
host_fn! { fn title(this: u64) -> *const u16 { unsafe { (*(this as *const Thing)).title.as_ptr() } } }
host_fn! { fn map(this: u64) -> *const i32 { unsafe { (*(this as *const Thing)).map.as_ptr() } } }
host_fn! {
    fn write(this: u64, block: *mut u8) {
        unsafe { write_rules(block, file_of(this)) }
    }
}
host_fn! {
    fn write_layout_file(this: u64, block: *mut u8) {
        unsafe { write_layout(block, file_of(this)) }
    }
}
host_fn! {
    fn serialize(this: u64, data: *mut u64, len: *mut u32) -> u8 {
        let file = file_of(this);
        unsafe {
            data.write(file.as_ptr() as u64);
            len.write(file.len() as u32);
        }
        1
    }
}
host_fn! {
    fn bind(_this: u64, device: u64, context: u64, chain: u64, last: u64) {
        call_log(format!("graphics {device:x} {context:x} {chain:x} {last:x}"));
    }
}
host_fn! {
    fn send(_this: u64, verb: i32, last: u64) {
        assert_eq!(last, 0);
        call_log(format!("send {verb}"));
        lock(&SENT).push(verb);
    }
}
host_fn! {
    fn start(_this: u64, host: u64, block: *const u8) -> u64 {
        assert!((block as usize).is_multiple_of(64));
        lock(&BLOCKS).push(unsafe { std::slice::from_raw_parts(block, BLOCK) }.to_vec());
        call_log("start");
        lock(&SENT).clear();
        if REFUSES.load(Acquire) {
            return 0;
        }
        let start = ThreadStart { entry: play, argument: host, stack_size: 1 << 20, priority: 0, suspended: false };
        1000 + u64::from(TURNS.spawn(start).unwrap().0)
    }
}

/// The host object as the engine sees it.
pub struct HostObject {
    pub ctx: *mut GuestCtx,
    pub address: u64,
}
impl HostObject {
    pub fn call(&self, slot: usize, args: &[u64]) -> u64 {
        unsafe {
            let table = *(self.address as *const *const u64);
            let mut all = vec![self.address];
            all.extend(args);
            let function = IMAGES.function_at(*table.add(slot)).unwrap();
            // Floats: the callers below put their bits into xmm2 themselves.
            call_guest(self.ctx, function, &all)
        }
    }
    /// A call whose third argument is a float.
    pub fn call_with_float(&self, slot: usize, second: u64, third: f32) {
        unsafe { (*self.ctx).xmm[2] = hn_abi::Xmm::from_f32(third) };
        self.call(slot, &[second, 0]);
    }
}

host_fn! {
    /// The engine's own thread.
    fn play[ctx](host: u64) -> u32 {
        let host = HostObject { ctx, address: host };
        if SILENT.load(Acquire) {
            return 3;
        }
        host.call_with_float(23, 5, 0.5);
        for i in 0..5 {
            let (mut id, mut name) = (0u64, [9u16; 32]);
            let here = host.call(88, &[&raw mut id as u64, name.as_mut_ptr() as u64, 64, i]) as u8;
            if here == 1 {
                let end = name.iter().position(|&c| c == 0).unwrap();
                let view = unsafe { *((host.call(34, &[id]) + 0x14) as *const u32) };
                call_log(format!("{} is {id:x}, view {view}", String::from_utf16_lossy(&name[..end])));
            }
        }
        let mut path = [0u16; 260];
        assert_eq!(host.call(46, &[3, path.as_mut_ptr() as u64, 260]) as u8, 1);
        let end = path.iter().position(|&c| c == 0).unwrap();
        call_log(format!("folder {}", String::from_utf16_lossy(&path[..end])));
        let events = host.call(10, &[]);
        let guid = HostObject { ctx, address: events }.call(147, &[]);
        call_log(format!("guid {:02x?}", unsafe { *(guid as *const [u8; 16]) }));
        assert_eq!(host.call(200, &[]), 0);
        host.call(38, &[0]);
        assert_eq!(unsafe { (*ctx).xmm[0] }.f32(), 1.0 / 60.0);

        if LETTERS.load(Acquire) {
            let letter = |c: char| {
                let mut out = [0u8; 26];
                let args = [c as u64, out.as_mut_ptr() as u64, 30, u64::from(1.0f32.to_bits()), 0];
                assert_eq!(host.call(62, &args) as u8, 1);
                // Rows from the top of the page.
                (i16::from_le_bytes([out[10], out[11]]), i16::from_le_bytes([out[14], out[15]]))
            };
            assert_eq!(host.call(63, &[0]), 0, "no page yet");
            letter('A');
            assert_eq!(host.call(63, &[0]), 0x71e);
            assert_eq!(host.call(63, &[0]), 0x71e, "nothing new, so nothing is sent");
            let (y, h) = letter('B');
            call_log(format!("B is in rows {y} to {}", y + h));
            assert_eq!(host.call(63, &[0]), 0x71e);
        }
        host.call(3, &[0]);
        host.call(3, &[1]);
        let (mut done, mut layout_in) = (0, None);
        let mut last = [0u8; 12];
        loop {
            host.call(1, &[0x77, 0]);
            let mut input = [0xFFu8; 0x130];
            assert_eq!(host.call(36, &[1, input.as_mut_ptr() as u64]) as u8, 1);
            let pad: [u8; 12] = input[0x120..0x12c].try_into().unwrap();
            if pad != last {
                call_log(format!("pad 2 {pad:02x?}"));
                last = pad;
            }
            let sent = lock(&SENT).get(done).copied();
            if let Some(verb) = sent {
                done += 1;
                match verb {
                    11 => layout_in = Some(if SLOW.load(Acquire) { 100 } else { 0 }),
                    13 if !STUBBORN.load(Acquire) => break,
                    _ => {}
                }
            }
            layout_in = match layout_in {
                Some(0) => { host.call(12, &[thing(LAYOUT, &map_layout(81))]); None }
                wait => wait.map(|n: u32| n - 1),
            };
            blocking(&TURNS, || std::thread::sleep(Duration::from_millis(1)));
        }
        host.call(3, &[13]);
        host.call(4, &[0, c"bye".as_ptr() as u64]);
        0
    }
}

// --- Stand-ins for the other parts ---

pub struct Images;
pub static IMAGES: Images = Images;
impl ImageLoader for Images {
    fn load(
        &self,
        _: &'static ConvertedImage,
        _: &Path,
        _: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        unimplemented!()
    }
    fn function_at(&self, target: u64) -> Option<GuestFn> {
        if target >= HOST_CODE {
            lock(&HOST)
                .get((target - HOST_CODE) as usize / 16)
                .map(|f| f.call)
        } else {
            let n = target.checked_sub(GAME_CODE)?;
            lock(&GAME).get(n as usize / 16).copied()
        }
    }
    fn address_of(&self, function: &HostFunction) -> u64 {
        let mut all = lock(&HOST);
        let n = all.iter().position(|f| f.name == function.name);
        let n = n.unwrap_or_else(|| {
            all.push(*function);
            all.len() - 1
        });
        HOST_CODE + 16 * n as u64
    }
    fn export(&self, base: u64, name: &str) -> Option<u64> {
        assert_eq!(base, ENGINE.address);
        Some(game_function(match name {
            "SetLibrarySettings" => settings,
            "CreateDataAccess" => create_access,
            "CreateGameEngine" => create_engine,
            _ => return None,
        }))
    }
    fn create_thread_environment(&self, _: MemoryRange) -> HostResult<NonNull<u8>> {
        unimplemented!()
    }
    unsafe fn free_thread_environment(&self, _: NonNull<u8>) {}
}

#[derive(Default)]
pub struct Turns {
    taken: Mutex<bool>,
    free: Condvar,
    ended: Mutex<Vec<bool>>,
    end: Condvar,
}
pub static TURNS: Turns = Turns {
    taken: Mutex::new(false),
    free: Condvar::new(),
    ended: Mutex::new(Vec::new()),
    end: Condvar::new(),
};
thread_local!(static MINE: Cell<bool> = const { Cell::new(false) });
impl Turns {
    fn wait_for(&self, thread: u32, limit: Option<Duration>) -> bool {
        let limit = limit.unwrap_or(Duration::from_secs(60));
        let ended = lock(&self.ended);
        let running = |all: &mut Vec<bool>| !all[thread as usize];
        let (ended, _) = self.end.wait_timeout_while(ended, limit, running).unwrap();
        ended[thread as usize]
    }
}
impl TurnScheduler for Turns {
    fn enter(&self) {
        assert!(!MINE.replace(true), "the turn twice");
        let mut taken = lock(&self.taken);
        while *taken {
            taken = self.free.wait(taken).unwrap();
        }
        *taken = true;
    }
    fn leave(&self) {
        assert!(MINE.replace(false), "no turn to give up");
        *lock(&self.taken) = false;
        self.free.notify_one();
    }
    fn holds_turn(&self) -> bool {
        MINE.get()
    }
    fn give_way(&self) {}
    fn spawn(&self, start: ThreadStart) -> HostResult<ThreadId> {
        let mut ended = lock(&self.ended);
        let number = ended.len();
        ended.push(false);
        std::thread::spawn(move || {
            let mut stack = vec![0u64; 1 << 17];
            let mut ctx = GuestCtx::new();
            ctx.rsp = (stack.as_mut_ptr() as u64 + (1 << 19)) & !15;
            ctx.rcx = start.argument;
            TURNS.enter();
            unsafe { enter_guest(&mut ctx, start.entry) };
            TURNS.leave();
            lock(&TURNS.ended)[number] = true;
            TURNS.end.notify_all();
        });
        Ok(ThreadId(number as u32))
    }
    fn resume(&self, _: ThreadId) -> HostResult<()> {
        unimplemented!()
    }
    fn join(&self, thread: ThreadId, limit: Option<Duration>) -> Option<u32> {
        self.wait_for(thread.0, limit).then_some(0)
    }
    fn current_thread(&self) -> ThreadId {
        unimplemented!()
    }
    fn set_priority(&self, _: ThreadId, _: i32) {}
    fn priority(&self, _: ThreadId) -> i32 {
        0
    }
    fn convert_thread_to_fiber(&self, _: u64) -> HostResult<FiberId> {
        unimplemented!()
    }
    fn convert_fiber_to_thread(&self) -> HostResult<()> {
        unimplemented!()
    }
    fn create_fiber(&self, _: ThreadStart) -> HostResult<FiberId> {
        unimplemented!()
    }
    fn switch_to_fiber(&self, _: FiberId) {
        unimplemented!()
    }
    fn delete_fiber(&self, _: FiberId) {}
}

host_fn! {
    fn WaitForSingleObject(handle: u64, milliseconds: u32) -> u32 {
        let limit = Duration::from_millis(milliseconds.into());
        let ended = blocking(&TURNS, || TURNS.wait_for(handle as u32 - 1000, Some(limit)));
        if ended { 0 } else { 0x102 }
    }
}

// Match tests serialize sessions. Use the same condition variable and
// mutex for the auto-reset event and thread end to avoid missed wakeups.
static SIGNAL: AtomicBool = AtomicBool::new(false);
pub static INFINITE_WAITS: AtomicU32 = AtomicU32::new(0);
pub static CLOSED: AtomicU32 = AtomicU32::new(0);
host_fn! {
    fn CreateEventW(_attr: u64, manual: u32, initial: u32, _name: u64) -> u64 {
        assert_eq!(manual, 0);
        SIGNAL.store(initial != 0, Release);
        777
    }
}
host_fn! {
    fn SetEvent(handle: u64) -> u32 {
        assert_eq!(handle, 777);
        let _guard = lock(&TURNS.ended);
        SIGNAL.store(true, Release);
        TURNS.end.notify_all();
        1
    }
}
host_fn! {
    fn CloseHandle(handle: u64) -> u32 {
        assert!(handle == 777 || handle >= 1000);
        CLOSED.fetch_add(1, Relaxed);
        1
    }
}
host_fn! {
    fn WaitForMultipleObjects(n: u32, handles: *const u64, all: u32, ms: u32) -> u32 {
        assert_eq!((n, all), (2, 0));
        let [thread, event] = unsafe { handles.cast::<[u64; 2]>().read() };
        assert_eq!(event, 777);
        let i = thread as usize - 1000;
        blocking(&TURNS, || {
            let ended = lock(&TURNS.ended);
            if ms == u32::MAX {
                INFINITE_WAITS.fetch_add(1, Release);
            }
            let (ended, _) = TURNS
                .end
                .wait_timeout_while(ended, Duration::from_millis(ms.into()), |v| {
                    !v[i] && !SIGNAL.load(Acquire)
                })
                .unwrap();
            if ended[i] {
                0
            } else if SIGNAL.swap(false, AcqRel) {
                1
            } else {
                0x102
            }
        })
    }
}

pub struct Windows;
impl Win32Host for Windows {
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction> {
        assert_eq!(dll, "KERNEL32.dll");
        hn_abi::host_table!{"KERNEL32.dll":WaitForSingleObject,WaitForMultipleObjects,SetEvent,CreateEventW,CloseHandle}.iter().find(|f|f.name==name).copied()
    }
    fn allocate(&self, at: Option<u64>, size: u64, _: Protection) -> HostResult<MemoryRange> {
        assert!(at.is_none() && TURNS.holds_turn());
        let layout = Layout::from_size_align(size as usize, 16384).unwrap();
        let address = unsafe { alloc_zeroed(layout) } as u64;
        Ok(MemoryRange { address, size })
    }
    fn free(&self, _: u64) -> HostResult<()> {
        unimplemented!()
    }
    fn protect(&self, _: MemoryRange, _: Protection) -> HostResult<()> {
        unimplemented!()
    }
    fn live_allocations(&self, _: &mut dyn FnMut(LiveAllocation)) {}
}

pub struct Input;
impl InputHost for Input {
    fn pad(&self, player: usize) -> Option<PadState> {
        Some(lock(&PADS)[player])
    }
    fn rumble(&self, player: usize, low: u16, high: u16) {
        call_log(format!("rumble {player} {low} {high}"));
    }
}

pub struct Graphics;
impl D3D11Backend for Graphics {
    fn create(
        &self,
        _: u32,
        _: u32,
        _: &'static dyn ShaderArchive,
        _: &'static dyn Presenter,
    ) -> HostResult<GraphicsObjects> {
        unimplemented!()
    }
    fn begin_game_step(&self, _: u64) {}
    fn finish(&self) {
        assert!(!TURNS.holds_turn());
        FINISHED.fetch_add(1, AcqRel);
    }
}

pub static PARTS: Parts = Parts {
    turns: &TURNS,
    images: &IMAGES,
    windows: &Windows,
    graphics: &Graphics,
    input: &Input,
    large_groups: false,
};
pub const GRAPHICS: GraphicsObjects = GraphicsObjects {
    device: 0xd0,
    context: 0xc0,
    swap_chain: 0x5c,
};

host_fn! {
    fn create_texture(_this: u64, desc: *const [u32; 11], data: *const (u64, u32, u32), out: *mut u64) -> i32 {
        let (desc, data) = unsafe { (*desc, *data) };
        // The letter A was drawn, so there is ink near the start of the page.
        let page = unsafe { std::slice::from_raw_parts(data.0 as *const u32, 1024 * 1024) };
        assert!(page[..1024 * 40].contains(&u32::MAX) && page[1024 * 40..].iter().all(|&p| p == 0));
        call_log(format!("texture {desc:?}, rows of {} bytes", data.1));
        unsafe { out.write(0x7e8) };
        0
    }
}
host_fn! {
    fn create_view(_this: u64, texture: u64, desc: u64, out: *mut u64) -> i32 {
        call_log(format!("view of {texture:x}, {desc}"));
        unsafe { out.write(0x71e) };
        0
    }
}
host_fn! {
    fn update(_this: u64, texture: u64, part: u32, area: *const [u32; 6], data: *const u32, row: u32, slice: u32) {
        let area = unsafe { *area };
        let rows = unsafe { std::slice::from_raw_parts(data, 1024 * (area[4] - area[1]) as usize) };
        assert!(rows.contains(&u32::MAX));
        call_log(format!("update {texture:x} {part} {area:?} {row} {slice}"));
    }
}
/// A device and a context that can do what the letters need.
pub fn drawing() -> GraphicsObjects {
    GraphicsObjects {
        device: thing(&[(5, create_texture), (7, create_view)], b""),
        context: thing(&[(48, update)], b""),
        swap_chain: 0x5c,
    }
}

/// A folder of its own for one test, gone afterwards.
pub struct Scratch(pub PathBuf);
impl Scratch {
    /// With fonts, and an engine folder with these files.
    pub fn new(name: &str, engine: &str, files: &[(&str, &[u8])]) -> Self {
        let path = std::env::temp_dir().join(format!("hn-mcc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("game").join(engine)).unwrap();
        std::fs::create_dir_all(path.join("fonts")).unwrap();
        let path = path.canonicalize().unwrap();
        for (file, bytes) in files {
            let to = path.join("game").join(engine).join(file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, bytes).unwrap();
        }
        for font in ["Eurostile", "TVNord", "TVNordBold", "Mono"] {
            let to = path.join("fonts").join(font).with_extension("ttf");
            std::fs::copy("/System/Library/Fonts/Supplemental/Arial.ttf", to).unwrap();
        }
        Self(path)
    }
    pub fn folders(&self) -> Folders {
        Folders::open(&self.0.join("private"), &self.0.join("game")).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Waits up to ten seconds for something to become true.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..2000 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("still waiting for: {what}; calls {:#?}", calls());
}
