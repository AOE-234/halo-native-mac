// Run the reference builder and our guest start path against the same
// rule bytes. The engine is a version-70 test double on both sides. No
// converted code executes here. See checks/CLASSIC-MCC.zsh for source checks.
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, HostResult, ImageLoader, InputHost, Win32Host, call_guest,
    host_fn,
    image::ConvertedImage,
    memory::{MemoryRange, image_base},
    services::{MatchOptions, Title},
};
use hn_mcc::{BLOCK_SIZE, Table};
use std::{path::Path, ptr::NonNull};
use title::{
    RULES, launch_spec,
    mcc_host::{Bindings, Interface, StartOptions},
};
#[rustfmt::skip]
#[path = "../../../hn-mcc/tests/common/mod.rs"]
pub(crate) mod common;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "../../../../referee/host/src/controller_map.rs"]
mod controller_map;
use common::{GRAPHICS, call_log, calls, lock};

// Windows and hashing names needed to compile the original (same interface
// shims as hn-h3/tests/original_host.rs). No file verification is delegated
// to this test stand-in.
use std::{
    ffi::{CStr, c_void},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicPtr, Ordering::*},
    },
};

// --- What the original's files expect around them ---

pub(crate) type Ptr = *mut c_void;
pub(crate) const LOCAL: u64 = 0x0009_0000_0000_0100;
pub(crate) const MCH: u64 = 0x434f_5543_4800_0001;
macro_rules! note {
    ($($arg:tt)*) => {{ let _ = format_args!($($arg)*); }};
}
macro_rules! fail {
    ($code:expr, $($arg:tt)*) => { panic!("the original stopped, {}: {}", $code, format_args!($($arg)*)) };
}

// Never formatted by us: they are the referee's files.
#[rustfmt::skip]
#[allow(clippy::all, dead_code, unused)]
#[path = "../../../../referee/host/src/engine.rs"]
mod engine;
#[rustfmt::skip]
#[allow(clippy::all, dead_code, unused)]
#[path = "../../../../referee/host/src/options.rs"]
mod original_settings;

struct Raw(u64);
impl core::Interface for Raw {
    fn as_raw(&self) -> Ptr {
        self.0 as Ptr
    }
}
struct Screen {
    dev: Raw,
    ctx: Raw,
    chain: Raw,
}
pub(crate) struct Game {
    s: options::Settings,
    screen: Screen,
    editor: AtomicBool,
}
static GAME: AtomicPtr<Game> = AtomicPtr::new(std::ptr::null_mut());
pub(crate) fn game() -> &'static Game {
    // SAFETY: set by `original` before it calls anything, and never freed.
    unsafe { &*GAME.load(Acquire) }
}

#[allow(non_snake_case)]
pub mod Win32 {
    pub mod Foundation {
        use crate::Ptr;
        pub use Handle as HANDLE;
        #[derive(Clone, Copy)]
        pub struct Handle(pub Ptr);
        impl HANDLE {
            pub fn is_invalid(self) -> bool {
                self.0.is_null() || self.0 as isize == -1
            }
        }
        pub use Module as HMODULE;
        #[derive(Clone, Copy)]
        pub struct Module(pub Ptr);
    }
    pub mod System {
        pub mod LibraryLoader {
            /// # Safety
            /// `name` is a C string.
            pub unsafe fn GetProcAddress(
                module: super::super::Foundation::HMODULE,
                name: crate::core::PCSTR,
            ) -> Option<unsafe extern "system" fn() -> isize> {
                assert!(module.0.is_null());
                crate::exported(name)
            }
        }
        pub mod SystemInformation {
            /// # Safety
            /// None needed.
            pub unsafe fn GetTickCount64() -> u64 {
                unreachable!("every case has a seed")
            }
        }
    }
}
pub mod core {
    pub use Pcstr as PCSTR;
    #[derive(Clone, Copy)]
    pub struct Pcstr(pub *const u8);
    pub trait Interface {
        fn as_raw(&self) -> crate::Ptr;
    }
}
/// Only `Settings::verify` uses it, which no test calls.
pub struct Sha256;
pub trait Digest: Sized {
    fn new() -> Self;
    fn update(&mut self, _: &[u8]);
    fn finalize(self) -> u8;
}
impl Digest for Sha256 {
    fn new() -> Self {
        unreachable!()
    }
    fn update(&mut self, _: &[u8]) {
        unreachable!()
    }
    fn finalize(self) -> u8 {
        unreachable!()
    }
}

pub(crate) mod options {
    pub use super::original_settings::Settings;
    pub fn read_asset(path: &str) -> Vec<u8> {
        if let Some(dir) = std::env::var_os("HN_CLASSIC_COLLECTION") {
            let bytes = std::fs::read(std::path::Path::new(&dir).join(path)).unwrap();
            assert!((1..=super::BLOCK_SIZE - 0x300).contains(&bytes.len()));
            return bytes;
        }
        // Ordinary cargo test also runs on machines without the collection.
        format!("fixture for {path}").into_bytes()
    }
}

static REFERENCE: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static RULE: Mutex<Vec<u8>> = Mutex::new(Vec::new());
fn reference_object(entries: &[(usize, Ptr)]) -> Ptr {
    let mut table = [std::ptr::null_mut(); 8];
    for &(slot, f) in entries {
        table[slot] = f;
    }
    Box::into_raw(Box::new(Box::into_raw(Box::new(table)))).cast()
}
extern "system" fn configure(_: *const [u16; 85]) {}
extern "system" fn access(out: *mut Ptr) -> i32 {
    unsafe { out.write(reference_object(&[(4, parse as *const () as Ptr)])) };
    70
}
extern "system" fn parse(_: Ptr, data: *const u8, n: u32) -> Ptr {
    *lock(&RULE) = unsafe { std::slice::from_raw_parts(data, n as usize) }.to_vec();
    reference_object(&[(7, write as *const () as Ptr)])
}
// Simulate a classic writer clobbering both map IDs and the mode, and
// copying the rule bytes starting at 0x300. No claim about DLL internals.
extern "system" fn write(_: Ptr, block: *mut u8) {
    let rule = lock(&RULE);
    unsafe {
        block.add(12).write_bytes(0xaa, 24);
        block
            .add(0x300)
            .copy_from_nonoverlapping(rule.as_ptr(), rule.len());
    }
}
extern "system" fn bind(_: Ptr, _: Ptr, _: Ptr, _: Ptr, _: Ptr) {}
extern "system" fn request(_: Ptr, _: Ptr) {}
extern "system" fn prepare(_: Ptr, _: i32) {}
extern "system" fn capture(_: Ptr, _: Ptr, block: Ptr) -> Ptr {
    *lock(&REFERENCE) = unsafe { std::slice::from_raw_parts(block.cast(), BLOCK_SIZE) }.to_vec();
    NonNull::<u8>::dangling().as_ptr().cast()
}
extern "system" fn make_game(out: *mut Ptr) -> i32 {
    let obj = reference_object(&[
        (1, bind as *const () as Ptr),
        (2, capture as *const () as Ptr),
        (4, request as *const () as Ptr),
        (5, prepare as *const () as Ptr),
    ]);
    unsafe { out.write(obj) };
    70
}
pub(crate) fn exported(name: core::PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    let f = match unsafe { CStr::from_ptr(name.0.cast()) }.to_bytes() {
        b"SetLibrarySettings" => configure as *const (),
        b"CreateDataAccess" => access as *const (),
        b"CreateGameEngine" => make_game as *const (),
        _ => return None,
    };
    Some(unsafe { std::mem::transmute::<*const (), unsafe extern "system" fn() -> isize>(f) })
}

fn original(o: &MatchOptions, t: &Table) {
    let mut args = vec![
        "--title".into(),
        RULES.folder.into(),
        "--mode".into(),
        o.mode.to_string(),
        "--map".into(),
        o.map.to_string(),
        "--players".into(),
        o.players.to_string(),
        "--seed".into(),
        o.seed.unwrap().to_string(),
        "--difficulty".into(),
        o.difficulty.to_string(),
    ];
    if let Some(rule) = &o.variant {
        args.extend(["--variant".into(), rule.clone()]);
    }
    if let Some(order) = &t.teams {
        args.extend([
            "--team-order".into(),
            order.iter().map(u8::to_string).collect(),
        ]);
    }
    let s = options::Settings::parse(args).unwrap();
    GAME.store(
        Box::into_raw(Box::new(Game {
            s,
            editor: AtomicBool::new(false),
            screen: Screen {
                dev: Raw(1),
                ctx: Raw(2),
                chain: Raw(3),
            },
        })),
        Release,
    );
    lock(&REFERENCE).clear();
    engine::start(
        Win32::Foundation::HMODULE(std::ptr::null_mut()),
        std::ptr::null_mut(),
    );
}

// The converted side uses the real host-function registry and guest ABI.
struct Images;
fn register(name: &'static str, call: GuestFn) -> u64 {
    hn_image::Loader.address_of(&HostFunction {
        dll: "test",
        name,
        call,
        finished: true,
    })
}
fn object(entries: &[(usize, GuestFn)]) -> u64 {
    let mut table = [0u64; 8];
    for &(slot, f) in entries {
        table[slot] = register("method", f);
    }
    Box::into_raw(Box::new(Box::into_raw(Box::new(table)))) as u64
}
host_fn! { fn languages(rows: *const [[u16;85];3]) {
    let mut expected = [0;85];
    expected[..5].copy_from_slice(&[101,110,45,85,83]);
    assert_eq!(unsafe {*rows}, [expected;3]);
    call_log("settings");
}}
host_fn! { fn data(out: *mut u64) -> i32 {
    call_log("data");
    unsafe { out.write(object(&[(4, parse_guest)])) };
    DATA_VERSION.load(Relaxed)
}}
static DATA_VERSION: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(70);
host_fn! { fn parse_guest(_this: u64, bytes: *const u8, n: u32) -> u64 {
    call_log("parse");
    let bytes = unsafe { std::slice::from_raw_parts(bytes, n as usize) };
    if bytes == b"refused" { return 0; }
    assert_eq!(bytes, &*lock(&RULE));
    object(&[(7, write_guest)])
}}
host_fn! { fn write_guest(_this: u64, block: *mut u8) {
    call_log("write");
    let rule = lock(&RULE);
    let b = unsafe { &mut *block.cast::<[u8;BLOCK_SIZE]>() };
    b[12..36].fill(0xaa);
    b[0x300..][..rule.len()].copy_from_slice(&rule);
}}
host_fn! { fn create(out: *mut u64) -> i32 {
    call_log("game");
    unsafe { out.write(object(&[(1, graphics), (2, start), (3, message), (4, resources), (5, level)])) };
    70
}}
host_fn! { fn graphics(_this:u64, device:u64, context:u64, a:u64, b:u64) {
    assert_eq!((device,context,a,b),(GRAPHICS.device,GRAPHICS.context,GRAPHICS.swap_chain,GRAPHICS.swap_chain));
    call_log("graphics");
}}
host_fn! { fn resources(_this:u64, device:u64) { assert_eq!(device, GRAPHICS.device); call_log("resources"); }}
host_fn! { fn level(_this:u64, id:i32) { assert_eq!(id,-1); call_log("level"); }}
host_fn! { fn start(_this:u64, host:u64, block:*const u8) -> u64 {
    assert_ne!(host,0);
    assert_eq!(block as usize % 64,0);
    if common::REFUSES.load(Relaxed) { call_log("refused start"); return 0; }
    lock(&common::BLOCKS).push(unsafe { std::slice::from_raw_parts(block,BLOCK_SIZE) }.to_vec());
    call_log("start");
    42
}}
host_fn! { fn message(_this:u64, verb:i32, arg:u64) { assert_eq!((verb,arg),(14,0)); call_log("14"); }}
host_fn! { fn quiet(_this:u64) -> u64 { 0 } }

impl ImageLoader for Images {
    fn export(&self, base: u64, name: &str) -> Option<u64> {
        assert_eq!(base, image_base(SLOT));
        Some(match name {
            "SetLibrarySettings" => register("settings", languages),
            "CreateDataAccess" => register("access", data),
            "CreateGameEngine" => register("game", create),
            _ => return None,
        })
    }
    fn function_at(&self, addr: u64) -> Option<GuestFn> {
        hn_image::Loader.function_at(addr)
    }
    fn address_of(&self, f: &HostFunction) -> u64 {
        hn_image::Loader.address_of(f)
    }
    fn load(
        &self,
        _: &'static ConvertedImage,
        _: &Path,
        _: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        unreachable!()
    }
    fn create_thread_environment(&self, _: MemoryRange) -> HostResult<NonNull<u8>> {
        unreachable!()
    }
    unsafe fn free_thread_environment(&self, _: NonNull<u8>) {
        unreachable!()
    }
}

fn preset(mode: i32, players: u32) -> (MatchOptions, Table) {
    let team = mode == 3 && players >= 3;
    let rule = if team {
        "game_variants/02_team_slayer.bin"
    } else {
        "game_variants/01_slayer.bin"
    };
    (
        MatchOptions {
            title: RULES.title,
            mode,
            players,
            difficulty: if players == 2 { 2 } else { 1 },
            insertion: 0,
            mission: -1,
            map: if mode == 1 { CAMPAIGN } else { SLAYER },
            variant: (mode == 3).then(|| rule.into()),
            layout: None,
            seed: Some(0x9123_4567_89ab_cdef),
        },
        Table {
            teams: team.then(|| vec![1, 0, 0, 1][..players as usize].to_vec()),
            ..Table::default()
        },
    )
}

fn exercise(mode: i32, players: u32, compare: bool) {
    let _guard = common::alone();
    let (o, t) = preset(mode, players);
    let variant = o
        .variant
        .as_ref()
        .map(|name| options::read_asset(&format!("{}/{name}", RULES.folder)));
    if compare {
        original(&o, &t);
    } else {
        *lock(&RULE) = variant.clone().unwrap();
    }
    let mut stack = [0u128; 128];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let mut maps = [[0; 66]; 4];
    let default = register("quiet", quiet);
    let mut host = Interface {
        table: 0,
        methods: [default; 256],
    };
    host.table = host.methods.as_ptr() as u64;
    let mut block = StartOptions {
        bytes: [0xcc; BLOCK_SIZE],
    };
    let spec = launch_spec(&o, &t, 7).unwrap();
    let mut bindings = |v| Bindings {
        graphics: GRAPHICS,
        host: &raw mut host,
        block: &raw mut block,
        variant: v,
        maps: &raw mut maps,
        extra: &|_| Ok(()),
    };
    if mode == 3 {
        for bad in [None, Some(&b""[..]), Some(&b"refused"[..])] {
            assert!(unsafe { spec.start(&raw mut ctx, &Images, bindings(bad)) }.is_err());
        }
        assert_eq!(calls(), ["settings", "data", "parse"]);
        lock(&common::CALLS).clear();
    }
    let started =
        unsafe { spec.start(&raw mut ctx, &Images, bindings(variant.as_deref())) }.unwrap();
    let h2 = RULES.title == Title::Halo2;
    assert_eq!(started.first_thread, 42);
    assert!(!started.ended(false, Some(0)));
    assert_eq!(started.ended(true, None), !(h2 && mode == 1));
    assert!(started.ended(true, Some(0)));
    let mut expected = vec!["settings", "data"];
    if mode == 3 {
        expected.extend(["parse", "write"]);
    }
    expected.extend(["game", "graphics", "resources", "level", "start"]);
    if !h2 {
        expected.push("14");
    }
    assert_eq!(calls(), expected);
    let got = lock(&common::BLOCKS).pop().unwrap();
    assert_eq!(got.len(), BLOCK_SIZE);
    if compare {
        let want = lock(&REFERENCE);
        assert_eq!(want.len(), BLOCK_SIZE);
        assert_eq!(
            got.iter().zip(want.iter()).position(|(a, b)| a != b),
            None,
            "first differing byte"
        );
        println!(
            "{} mode {mode} {players}p: {BLOCK_SIZE} bytes matched",
            RULES.folder
        );
    } else {
        assert_eq!(&got[0x2f0..0x2f4], &players.to_le_bytes());
        assert_eq!(&got[12..16], &mode.to_le_bytes());
        assert_eq!(&got[16..20], &SLAYER.to_le_bytes());
    }
    let mut changed: Vec<_> = (0..256).filter(|&i| host.methods[i] != default).collect();
    if h2 {
        assert_eq!(changed.pop(), Some(116));
        // Not in the original host, where the names of the rules stay keys such as "$slayer" on the screen.
        assert_eq!(changed.pop(), Some(54));
    }
    assert_eq!(changed, [30, 41, 42, 43, 48]);
    let this = &raw mut host as u64;
    let mut call = |slot: usize, args: &[u64]| {
        let f = Images.function_at(host.methods[slot]).unwrap();
        let mut all = vec![this];
        all.extend_from_slice(args);
        unsafe { call_guest(&raw mut ctx, f, &all) }
    };
    assert_eq!(started.roster(), None);
    let mut list = [0u8; 0x214];
    list[0x210..].copy_from_slice(&players.to_le_bytes());
    call(30, &[list.as_ptr() as u64]);
    call(30, &[0]);
    assert_eq!(started.roster(), Some(players as i32));
    let p = b"test";
    let mut peer = 0u64;
    let mut out = [0u8; 4];
    let ptr = p.as_ptr() as u64;
    assert_eq!(call(41, &[1, ptr, 4, 0]) as i32, -3);
    assert_eq!(call(41, &[MCH, ptr, 65537, 0]) as i32, -3);
    for i in [41, 42] {
        assert_eq!(call(i, &[MCH, ptr, 4, i as u64]), 4);
    }
    for (ch, n) in [(7, 0), (42, 4), (41, 4), (41, 0)] {
        assert_eq!(
            call(43, &[out.as_mut_ptr() as u64, 4, &raw mut peer as u64, ch]),
            n
        );
    }
    assert_eq!(peer, MCH);
    assert_eq!(&out, p);
    let mut path = *b"halo2\\x\0...";
    assert_eq!(call(48, &[0, path.as_mut_ptr() as u64, 11]), u64::from(h2));
    assert_eq!(
        &path,
        if h2 {
            b"G:\\halo2\\x\0"
        } else {
            b"halo2\\x\0..."
        }
    );
    if h2 {
        for seat in 0..=4 {
            let i = if seat < players as usize { seat } else { 0 };
            assert_eq!(call(116, &[LOCAL + seat as u64]), maps[i].as_ptr() as u64);
        }
        assert_eq!(maps, [controller_map::halo2(); 4]);
    }
    let view = spec.view_input(common::PARTS.input);
    assert_eq!(view.is_some(), mode == 1);
    if let Some(view) = view {
        lock(&common::PADS)[0].buttons = 0x1000;
        view.set_view_held(true);
        assert_eq!(view.pad(0).unwrap().buttons, 0x1020);
        assert_eq!(view.pad(1).unwrap().buttons, 0);
        view.set_view_held(false);
        assert_eq!(view.pad(0).unwrap().buttons, 0x1000);
        view.rumble(0, 1, 2);
        assert_eq!(calls().last().unwrap(), "rumble 0 1 2");
    }
    unsafe { started.detach() };
}

#[test]
fn campaign_1p() {
    exercise(1, 1, true);
}
#[test]
fn campaign_2p() {
    exercise(1, 2, true);
}
#[test]
fn slayer_2p() {
    exercise(3, 2, true);
}
#[test]
fn team_slayer_3p() {
    exercise(3, 3, true);
}
#[test]
fn team_slayer_4p() {
    exercise(3, 4, true);
}
// Halo Couch's command-line validator refuses this requested extension.
#[test]
fn solo_multiplayer() {
    exercise(3, 1, false);
}
#[test]
fn incompatible_data_and_failed_worker() {
    let _guard = common::alone();
    let (o, t) = preset(1, 1);
    let spec = launch_spec(&o, &t, 1).unwrap();
    let mut stack = [0u128; 128];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let mut host = Interface {
        table: 0,
        methods: [register("quiet", quiet); 256],
    };
    host.table = host.methods.as_ptr() as u64;
    let mut block = StartOptions {
        bytes: [0; BLOCK_SIZE],
    };
    let mut maps = [[0; 66]; 4];
    let mut attempt = || unsafe {
        spec.start(
            &raw mut ctx,
            &Images,
            Bindings {
                graphics: GRAPHICS,
                host: &raw mut host,
                block: &raw mut block,
                variant: None,
                maps: &raw mut maps,
                extra: &|_| Ok(()),
            },
        )
    };
    DATA_VERSION.store(69, Relaxed);
    let result = attempt();
    DATA_VERSION.store(70, Relaxed);
    assert!(result.err().unwrap().0.contains("CreateDataAccess"));
    assert_eq!(calls(), ["settings", "data"]);
    common::REFUSES.store(true, Relaxed);
    assert!(attempt().is_err());
    assert_eq!(calls().last().unwrap(), "refused start");
    // A failed worker must release its registration and never send CE message 14.
    common::REFUSES.store(false, Relaxed);
    let retry = attempt().unwrap();
    unsafe { retry.detach() };
    lock(&common::BLOCKS).clear();
}

#[test]
fn invalid_options() {
    for (m, p) in [(1, 0), (1, 5), (3, 5), (2, 1)] {
        let (mut o, t) = preset(1, 1);
        o.mode = m;
        o.players = p;
        if m == 3 {
            o.variant = Some("rules.bin".into());
        }
        assert!(launch_spec(&o, &t, 1).is_err());
    }
    let (mut o, t) = preset(3, 2);
    o.layout = Some("layout".into());
    assert!(launch_spec(&o, &t, 1).is_err());
    o.layout = None;
    o.variant = None;
    assert!(launch_spec(&o, &t, 1).is_err());
}
