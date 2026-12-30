//! Runs the original match host's own source (`referee/host/src/engine.rs` and `options.rs`, unchanged, only read)
//! beside ours. Both start a made-up engine that keeps the same rules, with the same choices, and every byte they hand
//! to it is compared.
//!
//! The original wants the crates `windows` and `sha2`. This file answers to both names with the few items it uses.
#[path = "../../hn-mcc/tests/common/mod.rs"]
mod common;

extern crate self as sha2;
extern crate self as windows;

use common::{
    BLOCK, BLOCKS, ENGINE, GRAPHICS, IMAGES, PARTS, SILENT, Scratch, TURNS, accepts, alone, lock,
    map_layout, until, write_layout, write_rules,
};
use hn_abi::{
    MccHost,
    services::{MatchOptions, MatchState, Title},
};
use hn_h3::{RULES, presets};
use hn_mcc::{
    Engine, EngineRules, Mcc, ModeRules, Settings, Table, catalogue, on_game_thread,
    options as ours,
};
use std::{
    ffi::{CStr, c_void},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicPtr, Ordering::*},
    },
};

// --- What the original's files expect around them ---

type Ptr = *mut c_void;
const LOCAL: u64 = 0x0009_0000_0000_0100;
const MCH: u64 = 0x434f_5543_4800_0001;
macro_rules! note {
    ($($arg:tt)*) => {{ let _ = format_args!($($arg)*); }};
}
macro_rules! fail {
    ($code:expr, $($arg:tt)*) => { panic!("the original stopped, {}: {}", $code, format_args!($($arg)*)) };
}

// Never formatted by us: they are the referee's files.
#[rustfmt::skip]
#[allow(clippy::all, dead_code, unused)]
#[path = "../../../referee/host/src/engine.rs"]
mod engine;
#[rustfmt::skip]
#[allow(clippy::all, dead_code, unused)]
#[path = "../../../referee/host/src/options.rs"]
mod options;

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
struct Game {
    s: options::Settings,
    screen: Screen,
    editor: AtomicBool,
}
static GAME: AtomicPtr<Game> = AtomicPtr::new(std::ptr::null_mut());
fn game() -> &'static Game {
    // SAFETY: set by `original` before it calls anything, and never freed.
    unsafe { &*GAME.load(Acquire) }
}

#[allow(non_snake_case)]
pub mod Win32 {
    pub mod Foundation {
        use crate::Ptr;
        #[derive(Clone, Copy)]
        pub struct HANDLE(pub Ptr);
        impl HANDLE {
            pub fn is_invalid(self) -> bool {
                self.0.is_null() || self.0 as isize == -1
            }
        }
        #[derive(Clone, Copy)]
        pub struct HMODULE(pub Ptr);
    }
    pub mod System {
        pub mod LibraryLoader {
            /// # Safety
            /// `name` is a C string.
            pub unsafe fn GetProcAddress(
                _: super::super::Foundation::HMODULE,
                name: crate::core::PCSTR,
            ) -> Option<unsafe extern "system" fn() -> isize> {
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
    #[derive(Clone, Copy)]
    pub struct PCSTR(pub *const u8);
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
    fn update(&mut self, _: &[u8]) {}
    fn finalize(self) -> u8 {
        0
    }
}

// --- The made-up engine again, for functions called the ordinary way ---

#[repr(C)]
struct Thing {
    table: *const Ptr,
    file: Vec<u8>,
    map: [i32; 4],
    title: Vec<u16>,
}
fn thing(entries: &[(usize, Ptr)], file: &[u8]) -> Ptr {
    let mut table = vec![std::ptr::null_mut(); 16];
    for &(slot, function) in entries {
        table[slot] = function;
    }
    Box::into_raw(Box::new(Thing {
        table: table.leak().as_ptr(),
        file: file.to_vec(),
        map: [file.first().map_or(0, |&b| b.into()), 0, 0, 0],
        title: "a\ttitle é".encode_utf16().chain([0]).collect(),
    }))
    .cast()
}
/// # Safety
/// `this` was made by `thing`.
unsafe fn of(this: Ptr) -> &'static Thing {
    unsafe { &*this.cast::<Thing>() }
}

extern "system" fn settings(languages: *const [[u16; 85]; 3]) {
    let text: Vec<u16> = "en-US".encode_utf16().chain([0; 80]).collect();
    assert!(unsafe { &*languages }.iter().all(|row| row[..] == text));
}
extern "system" fn create_access(out: *mut Ptr) -> i32 {
    let entries = [
        (1, parse_layout as *const () as Ptr),
        (2, default_layout as *const () as Ptr),
        (4, parse_rules as *const () as Ptr),
    ];
    unsafe { out.write(thing(&entries, b"")) };
    70
}
extern "system" fn create_engine(out: *mut Ptr) -> i32 {
    let entries = [1, 4, 5]
        .map(|slot| (slot, nothing as *const () as Ptr))
        .into_iter()
        .chain([(2, start as *const () as Ptr)]);
    unsafe { out.write(thing(&entries.collect::<Vec<_>>(), b"")) };
    70
}
extern "system" fn nothing() {}
fn file(write: Ptr, data: *const u8, len: u32) -> Ptr {
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    if !accepts(bytes) {
        return std::ptr::null_mut();
    }
    let entries = [
        (0, nothing as *const () as Ptr),
        (1, title as *const () as Ptr),
        (3, title as *const () as Ptr),
        (7, write),
        (13, map as *const () as Ptr),
    ];
    thing(&entries, bytes)
}
extern "system" fn parse_rules(_: Ptr, data: *const u8, len: u32) -> Ptr {
    file(put_rules as *const () as Ptr, data, len)
}
extern "system" fn parse_layout(_: Ptr, data: *const u8, len: u32) -> Ptr {
    file(put_layout as *const () as Ptr, data, len)
}
extern "system" fn default_layout(_: Ptr, id: *const i32) -> Ptr {
    let bytes = map_layout(unsafe { *id });
    parse_layout(std::ptr::null_mut(), bytes.as_ptr(), bytes.len() as u32)
}
extern "system" fn put_rules(this: Ptr, block: *mut u8) {
    unsafe { write_rules(block, &of(this).file) }
}
extern "system" fn put_layout(this: Ptr, block: *mut u8) {
    unsafe { write_layout(block, &of(this).file) }
}
extern "system" fn title(this: Ptr) -> *const u16 {
    unsafe { of(this) }.title.as_ptr()
}
extern "system" fn map(this: Ptr) -> *const i32 {
    unsafe { of(this) }.map.as_ptr()
}
static ORIGINAL: Mutex<Vec<u8>> = Mutex::new(Vec::new());
extern "system" fn start(_: Ptr, _: Ptr, block: *const u8) -> Ptr {
    *lock(&ORIGINAL) = unsafe { std::slice::from_raw_parts(block, BLOCK) }.to_vec();
    1 as Ptr
}
fn exported(name: core::PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    let name = unsafe { CStr::from_ptr(name.0.cast()) };
    let function = match name.to_bytes() {
        b"SetLibrarySettings" => settings as *const (),
        b"CreateDataAccess" => create_access as *const (),
        b"CreateGameEngine" => create_engine as *const (),
        _ => return None,
    };
    Some(unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn() -> isize>(function)
    })
}

// --- The comparison ---

/// The command line today's app would give the original for this match.
fn arguments(folder: &str, o: &MatchOptions, t: &Table) -> Vec<String> {
    let s = &t.settings;
    let mut args: Vec<String> = Vec::new();
    let mut add = |name: &str, value: String| args.extend([name.to_string(), value]);
    add("--title", folder.into());
    add("--mode", o.mode.to_string());
    add("--map", o.map.to_string());
    add("--players", o.players.to_string());
    add("--difficulty", o.difficulty.to_string());
    add("--insertion", o.insertion.to_string());
    add("--mission", o.mission.to_string());
    add("--seed", o.seed.unwrap().to_string());
    add("--width", s.width.to_string());
    add("--height", s.height.to_string());
    add("--quality", s.quality.to_string());
    add("--fov", s.field_of_view.to_string());
    if let Some(name) = &o.variant {
        add("--variant", name.clone());
    }
    if let Some(name) = &o.layout {
        add("--layout", name.clone());
    }
    match &t.teams {
        Some(order) if !order.is_empty() => {
            add("--team-order", order.iter().map(u8::to_string).collect());
        }
        Some(_) => args.push("--teams".into()),
        None => {}
    }
    match s.volume {
        Some(volume) => args.extend(["--volume".into(), volume.to_string()]),
        None => args.push("--mute".into()),
    }
    args
}

/// Runs the original. It reads the game's files from the current folder.
fn original(args: Vec<String>) -> &'static Game {
    let s = options::Settings::parse(args.clone()).unwrap_or_else(|e| panic!("{e}: {args:?}"));
    let game = Box::leak(Box::new(Game {
        s,
        screen: Screen {
            dev: Raw(GRAPHICS.device),
            ctx: Raw(GRAPHICS.context),
            chain: Raw(GRAPHICS.swap_chain),
        },
        editor: AtomicBool::new(false),
    }));
    GAME.store(game, Release);
    lock(&ORIGINAL).clear();
    engine::start(
        Win32::Foundation::HMODULE(std::ptr::null_mut()),
        std::ptr::null_mut(),
    );
    game
}

fn first_difference(ours: &[u8], theirs: &[u8]) -> Option<usize> {
    assert_eq!((ours.len(), theirs.len()), (BLOCK, BLOCK));
    (0..BLOCK).find(|&i| ours[i] != theirs[i])
}

const FILES: &[(&str, &[u8])] = &[
    ("game_variants/slayer-0_010.bin", b"\x02made-up slayer"),
    ("game_variants/00_sandbox-0_010.bin", b"\x05made-up forge"),
    ("game_variants/Zebra.bin", b"\x09last by name"),
    ("game_variants/broken.bin", b"\xFFrefused"),
    ("game_variants/other.txt", b"not a rule file"),
    ("map_variants/made_up.mvar", b"\x51made-up layout"),
    ("hopper_map_variants/second.mvar", b"\x59made-up layout"),
];

#[test]
fn every_byte_is_the_same_as_the_original_hosts() {
    let _one = alone();
    let s = Scratch::new("original", "halo3", FILES);
    std::env::set_current_dir(s.0.join("game")).unwrap();
    let mut parts = PARTS;
    parts.large_groups = true;
    let mcc = Mcc::new(parts, &RULES, ENGINE, s.folders(), s.0.join("fonts"));
    // The made-up engine takes the block and ends.
    SILENT.store(true, Release);

    let mut cases = vec![
        ("Guardian, 2 players".to_string(), presets::guardian_2p()),
        ("Valhalla, 4 players".into(), presets::valhalla_4p()),
        ("The Storm, 2 players".into(), presets::the_storm_2p()),
    ];
    // Every number of players and way to make teams, with each of the other choices changed at least once.
    let teams = [None, Some(vec![]), Some(vec![7, 0, 3, 1])];
    for (n, players) in (1..=4).cycle().take(48).enumerate() {
        let campaign = players == 1 || n % 3 == 0;
        let (mut o, mut t) = if campaign {
            presets::the_storm_2p()
        } else {
            presets::guardian_2p()
        };
        o.players = players;
        o.difficulty = (n % 4) as i32;
        o.seed = Some(u64::MAX / (n as u64 + 1));
        if campaign {
            o.map = 70 + (n % 9) as i32;
            o.insertion = (n % 31) as i32;
            o.mission = (n % 52) as i32 - 1;
        } else {
            o.layout = [None, Some("map_variants/made_up.mvar".into())][n % 2].clone();
            if n % 5 == 0 {
                o.variant = Some("game_variants/00_sandbox-0_010.bin".into());
            }
        }
        t.teams = teams[n % 3].clone().map(|mut order: Vec<u8>| {
            order.truncate(players as usize);
            order
        });
        t.settings.field_of_view = 60 + n as u32;
        t.settings.volume = (n % 7 != 0).then_some(2 * n as u8);
        cases.push((format!("case {n}: {o:?} {:?}", t.teams), (o, t)));
    }

    for (what, (options, table)) in &cases {
        let theirs = original(arguments("halo3", options, table));
        lock(&BLOCKS).clear();
        mcc.set_table(table.clone());
        mcc.start(options, GRAPHICS)
            .unwrap_or_else(|e| panic!("{e}: {what}"));
        until("the end", || {
            matches!(mcc.state(), MatchState::Ended { .. })
        });
        assert_eq!(
            first_difference(&lock(&BLOCKS)[0], &lock(&ORIGINAL)),
            None,
            "{what}"
        );
        // What the players' own settings look like.
        for (i, &at) in engine::profiles(&theirs.s).iter().enumerate() {
            let want = unsafe { *(at as *const [u8; 0xc00]) };
            assert_eq!(
                ours::profile(&RULES, &table.settings, i),
                want,
                "{what}, player {i}"
            );
        }
    }
    println!(
        "{} matches, {} bytes each: no difference",
        cases.len(),
        BLOCK
    );

    // One changed bit is found.
    let mut changed = lock(&ORIGINAL).clone();
    changed[0x12345] ^= 1;
    assert_eq!(first_difference(&changed, &lock(&ORIGINAL)), Some(0x12345));

    // The same list of files, line by line. The original writes it to a path that is only a file name here.
    let mut args = arguments("halo3", &cases[0].1.0, &cases[0].1.1);
    args.push("--catalog".into());
    let listed = options::Settings::parse(args).unwrap();
    engine::catalog(Win32::Foundation::HMODULE(std::ptr::null_mut()), &listed).unwrap();
    let theirs = std::fs::read_to_string(r"C:\Couch\catalog-halo3.tsv").unwrap();
    let folders = s.folders();
    let (rows, refused) = on_game_thread(&TURNS, move |ctx| {
        // SAFETY: the registers of this thread, which holds the turn, and the made-up engine.
        let engine = unsafe { Engine::new(ctx, &IMAGES, ENGINE.address) };
        catalogue(engine, &RULES, &folders)
    })
    .unwrap()
    .unwrap();
    let lines: String = rows.iter().map(|r| r.line() + "\n").collect();
    assert_eq!((rows.len(), lines), (5, theirs));
    assert_eq!(refused, ["game_variants/broken.bin"]);

    all_seven_engines(&s);
}

/// The header and the players' settings of the other six, whose crates come later.
fn all_seven_engines(s: &Scratch) {
    let mode = |mode, names_campaign| ModeRules {
        mode,
        fewest: 1,
        most: 4,
        names_campaign,
        needs_variant: false,
        leave_ms: 0,
    };
    let campaign: &'static [ModeRules] = vec![
        mode(1, true),
        mode(2, false),
        mode(3, false),
        mode(5, false),
    ]
    .leak();
    let second: &'static [ModeRules] = vec![mode(1, false), mode(3, false)].leak();
    let fourth: &'static [ModeRules] = vec![mode(1, true), mode(2, true), mode(3, false)].leak();
    for (title, folder, modes) in [
        (Title::Halo1, "halo1", campaign),
        (Title::Halo2, "halo2", second),
        (Title::Groundhog, "groundhog", campaign),
        (Title::Halo3, "halo3", campaign),
        (Title::Halo3Odst, "halo3odst", campaign),
        (Title::HaloReach, "haloreach", campaign),
        (Title::Halo4, "halo4", fourth),
    ] {
        let rules = EngineRules {
            title,
            folder,
            modes,
            classic: matches!(title, Title::Halo1 | Title::Halo2),
            second_colours: (title == Title::HaloReach).then_some(0xca),
            ..RULES
        };
        std::fs::create_dir_all(s.0.join("game").join(folder)).unwrap();
        std::fs::write(
            s.0.join("game").join(folder).join("r.bin"),
            b"\x02 overwrites",
        )
        .unwrap();
        for m in modes {
            let (mut o, t) = presets::valhalla_4p();
            (o.title, o.mode, o.variant) = (title, m.mode, None);
            if rules.classic || m.mode == 3 {
                o.variant = Some("r.bin".into());
            }
            // Only the two old engines put back what a rule file overwrites.
            if !rules.classic && m.mode == 3 {
                std::fs::write(s.0.join("game").join(folder).join("r.bin"), b"\x02 plain").unwrap();
            }
            let theirs = original(arguments(folder, &o, &t));
            let header = ours::header(&rules, &o, &t, o.seed.unwrap());
            assert_eq!(
                header,
                lock(&ORIGINAL)[..0x300],
                "{folder}, mode {}",
                m.mode
            );
            for (i, &at) in engine::profiles(&theirs.s).iter().enumerate() {
                let want = unsafe { *(at as *const [u8; 0xc00]) };
                assert_eq!(ours::profile(&rules, &t.settings, i), want, "{folder}");
            }
        }
    }
}

#[test]
fn the_same_choices_are_refused() {
    let table = |teams: Option<Vec<u8>>| Table {
        settings: Settings::default(),
        teams,
        names: vec![],
    };
    let mut both = [0; 2];
    // The original does not know that Halo 3 has no Spartan Ops (2) and no Firefight (5). We refuse them.
    for mode in [2, 5] {
        let mut o = presets::guardian_2p().0;
        o.mode = mode;
        assert!(ours::check(&RULES, &o, &table(None)).is_err());
    }
    for mode in [0, 1, 3, 4] {
        for players in 0..6 {
            for map in [-1, 0, 230, 231] {
                for (difficulty, insertion, mission) in [
                    (1, 0, -1),
                    (4, 0, 0),
                    (3, 31, 0),
                    (0, 30, 50),
                    (0, 0, 51),
                    (-1, 0, 0),
                ] {
                    for teams in [None, Some(vec![0, 7]), Some(vec![8, 0])] {
                        for variant in [
                            None,
                            Some("a/b.bin"),
                            Some("../b.bin"),
                            Some("/b.bin"),
                            Some("b:c.bin"),
                        ] {
                            let o = MatchOptions {
                                title: Title::Halo3,
                                mode,
                                map,
                                players,
                                difficulty,
                                insertion,
                                mission,
                                variant: variant.map(Into::into),
                                layout: None,
                                seed: Some(1),
                            };
                            let t = table(teams.clone());
                            let original = |o: &MatchOptions| {
                                options::Settings::parse(arguments("halo3", o, &t)).is_ok()
                            };
                            let mut theirs = original(&o);
                            // The original wants two players for Forge and custom games. The player wants to play them
                            // alone too, so there one player may choose what two may there. The teams here are for two.
                            if (mode, players) == (3, 1) {
                                assert!(!theirs, "{o:?} {t:?}");
                                let two = MatchOptions {
                                    players: 2,
                                    ..o.clone()
                                };
                                theirs = teams.is_none() && original(&two);
                            }
                            assert_eq!(ours::check(&RULES, &o, &t).is_ok(), theirs, "{o:?} {t:?}");
                            both[usize::from(theirs)] += 1;
                        }
                    }
                }
            }
        }
    }
    println!(
        "{} choices refused by both, {} taken by both",
        both[0], both[1]
    );
    assert!(both[0] > 100 && both[1] > 10);
}
