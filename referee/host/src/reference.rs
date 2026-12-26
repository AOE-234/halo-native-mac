//! Referee only. Fixes the engine's time step and inputs, and records its state
//! after every game tick. Offsets are for halo3.dll 1.3528 (SHA-256 checked at load).
//! Calls are redirected in memory only. The file on disk is never touched.
use crate::{SHUTDOWN, game, options::Settings};
use halo_wire::HCPad;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HMODULE,
    System::{Diagnostics::Debug::FlushInstructionCache, Memory::*, Threading::*},
};

const CALL_ELAPSED: usize = 0xb2750; // main loop: call elapsed_seconds()
const FN_ELAPSED: usize = 0xb0edc;
const CALL_TICK: usize = 0xef0a9; // game_update: call game_tick()
const FN_TICK: usize = 0xef120;
const FN_NEW_SEED: usize = 0x1095f0; // rand() ^ milliseconds ^ time()
const FN_MILLISECONDS: usize = 0x9d22c;
const IMPORT_TIME: usize = 0x6fab80; // _time64
const IMAGE: usize = 0x4768000;
const IMPORT_SRAND: usize = 0x6fab98;
const IMPORT_RAND: usize = 0x6faba0;
const CALL_FADE: usize = 0x12f247; // loading screen fade: call draw_while_waiting()
const FN_WAITING: usize = 0xb31fc;
const FN_TAKE_DRAWING: usize = 0xb1778; // the main thread takes over drawing, now
/// Two slots that hand each finished pass of play to the drawing code.
const RING: usize = 0x21b5ca8;
const RING_READY: [usize; 2] = [0xc, 0x24]; // slot holds a frame that is not drawn yet
const RING_IN: usize = 0x68; // frames put in since the level was made; picks the slot
const RING_OUT: usize = 0x6c; // frames taken out
const TLS_PARTICLES: usize = 0x4f0;
const ONE_THREAD: usize = 0x1e434a8; // requests, one per bit; bit 0 is cleared every pass
const DRAW_THREAD: usize = 0x8ddf18; // 1 = its own thread, 0 = the main thread draws
const FADE_BEGAN: usize = 0xa65a5c; // milliseconds
const LAST_DRAWN: usize = 0x20b9768; // milliseconds
const DATA: usize = 0x8d0000; // start of the engine's own variables
/// 24 December 2026, 12:00 UTC.
const NOON: i64 = 1_798_113_600;
const TLS_INDEX: usize = 0xa39f9c;
const LOCAL_SEED: usize = 0x2d6731c;
const TLS_TIME: usize = 0xc8; // game_time_globals, elapsed ticks at +0xc
const TLS_SEED: usize = 0x550; // simulation random seed (compared by the engine's own sync check)
pub const SLOTS: usize = 0x5e0 / 8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static TLS: AtomicUsize = AtomicUsize::new(0);
pub static TICK: AtomicU32 = AtomicU32::new(0);
static LOOPS: AtomicU32 = AtomicU32::new(0);
static STATE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static SEEDS: AtomicU32 = AtomicU32::new(0);
static EXPECTED: AtomicU32 = AtomicU32::new(0);
static ONE_DRAWS: AtomicBool = AtomicBool::new(false);
static OWED: AtomicBool = AtomicBool::new(false);
static MISSED: AtomicU32 = AtomicU32::new(0);
static FIRST_LOOP: AtomicU32 = AtomicU32::new(0);
static OPENED: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Option<BufWriter<File>>> = Mutex::new(None);
static POLLS: Mutex<Option<BufWriter<File>>> = Mutex::new(None);
static INPUT: OnceLock<Vec<(u32, usize, HCPad)>> = OnceLock::new();
static KNOWN: LazyLock<Mutex<HashMap<usize, bool>>> = LazyLock::new(Default::default);
static BLOCKS: Mutex<Vec<(usize, usize, usize)>> = Mutex::new(Vec::new());

pub const DIR: &str = r"C:\Couch\ref";

unsafe fn redirect(site: usize, expect: usize, thunk: usize) {
    let base = BASE.load(Relaxed);
    let at = (base + site) as *mut u8;
    unsafe {
        let old = at.add(1).cast::<i32>().read_unaligned();
        if *at != 0xe8 || (base + site + 5).wrapping_add_signed(old as isize) != base + expect {
            fail!(60, "Unexpected code at halo3+{site:x}")
        }
        let delta = thunk as i64 - (base + site + 5) as i64;
        let Ok(delta) = i32::try_from(delta) else {
            fail!(61, "Hook memory too far away")
        };
        let mut old = PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(at.cast(), 5, PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            fail!(62, "Cannot redirect halo3+{site:x}")
        }
        at.add(1).cast::<i32>().write_unaligned(delta);
        let _ = VirtualProtect(at.cast(), 5, old, &mut old);
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(at.cast()), 5);
    }
}

unsafe fn patch(at: usize, expect: &[u8], bytes: &[u8]) {
    unsafe {
        if std::slice::from_raw_parts(at as *const u8, expect.len()) != expect {
            fail!(60, "Unexpected code at {at:x}")
        }
        let mut old = PAGE_PROTECTION_FLAGS(0);
        let p = at as *mut u8;
        if VirtualProtect(p.cast(), bytes.len(), PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            fail!(62, "Cannot change {at:x}")
        }
        p.copy_from(bytes.as_ptr(), bytes.len());
        let _ = VirtualProtect(p.cast(), bytes.len(), old, &mut old);
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(p.cast()), bytes.len());
    }
}
/// Every seed the engine invents from the clock becomes the chosen one.
extern "system" fn new_seed() -> u32 {
    SEEDS.fetch_add(1, Relaxed);
    game().s.seed as u32
}
/// The engine's millisecond counter. Real until the level is loaded (loading
/// needs it), then exactly 1/60 s per pass of the main loop.
extern "system" fn milliseconds() -> u32 {
    const START: u32 = 30_000;
    match FIRST_LOOP.load(Acquire) {
        0 => (crate::now_ms() as u32).min(START),
        first => {
            let passes = u64::from(LOOPS.load(Relaxed).wrapping_sub(first));
            START + (passes * 1000 / 60) as u32
        }
    }
}
/// While it loads, the engine seeds rand() with the clock and draws a random
/// emblem for each player (halo3+2d946a and halo3+2d96ef). That is before any
/// hook, so the same draw is made again here with the fixed calendar.
unsafe fn emblems(base: usize) {
    let import = |at: usize| unsafe { ((base + at) as *const usize).read() };
    let srand: extern "system" fn(u32) = unsafe { std::mem::transmute(import(IMPORT_SRAND)) };
    let rand: extern "system" fn() -> i32 = unsafe { std::mem::transmute(import(IMPORT_RAND)) };
    let mut found = 0;
    for at in (base + DATA..base + IMAGE - 8).step_by(4) {
        let p = at as *mut u8;
        let old = unsafe { p.cast::<[u8; 8]>().read() };
        // Fixed part of the default emblem: 00 1b 0a 02 00 00.
        if old[2..] == [0, 0x1b, 0x0a, 2, 0, 0] && old[0] < 80 && old[1] < 48 {
            srand(NOON as u32);
            let new = [(rand() % 80) as u8, (rand() % 48) as u8];
            unsafe { p.cast::<[u8; 2]>().write(new) };
            note!(
                "Emblem at halo3+{:x}: {:?} -> {new:?}",
                at - base,
                &old[..2]
            );
            found += 1
        }
    }
    srand(NOON as u32);
    note!("{found} emblems drawn again");
}
/// The calendar stands still.
extern "system" fn calendar(out: *mut i64) -> i64 {
    if !out.is_null() {
        unsafe { out.write(NOON) }
    }
    NOON
}

pub fn install(module: HMODULE, s: &Settings) {
    if s.title != "halo3" || s.record.is_empty() {
        return;
    }
    let base = module.0 as usize;
    BASE.store(base, Release);
    let _ = std::fs::create_dir_all(DIR);
    if !s.input.is_empty() {
        let text = std::fs::read_to_string(format!(r"C:\Couch\{}", s.input))
            .unwrap_or_else(|e| fail!(63, "Cannot read input recording ({e})"));
        let rows = text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let v: Vec<i32> = l.split(',').map(|x| x.trim().parse().unwrap()).collect();
                (
                    v[0] as u32,
                    v[1] as usize,
                    HCPad {
                        buttons: v[2] as u16,
                        left_trigger: v[3] as u8,
                        right_trigger: v[4] as u8,
                        lx: v[5] as i16,
                        ly: v[6] as i16,
                        rx: v[7] as i16,
                        ry: v[8] as i16,
                        ..Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();
        note!("Reference input rows {}", rows.len());
        INPUT.set(rows).ok();
    }
    unsafe {
        let mut hint = (base + 0x4770000) & !0xffff;
        let page = loop {
            let p = VirtualAlloc(
                Some(hint as _),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            if !p.is_null() {
                break p as usize;
            }
            hint += 0x10000;
            if hint > base + 0x7000_0000 {
                fail!(61, "No memory near the engine")
            }
        };
        let p = page as *mut u8;
        // mov rax, gs:[58h]; mov ecx, index; mov rax, [rax+rcx*8]; ret
        let index = ((base + TLS_INDEX) as *const u32).read();
        let mut code = vec![0x65, 0x48, 0x8b, 0x04, 0x25, 0x58, 0, 0, 0, 0xb9];
        code.extend(index.to_le_bytes());
        code.extend([0x48, 0x8b, 0x04, 0xc8, 0xc3]);
        p.copy_from(code.as_ptr(), code.len());
        TLS.store(page, Release);
        for (n, target) in [
            (64usize, elapsed as *const () as usize),
            (96, tick as *const () as usize),
            (128, fade as *const () as usize),
        ] {
            let q = p.add(n);
            q.copy_from([0xff, 0x25, 0, 0, 0, 0].as_ptr(), 6);
            q.add(6).cast::<usize>().write_unaligned(target);
        }
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(page as _), 256);
        if s.fixed_step {
            redirect(CALL_ELAPSED, FN_ELAPSED, page + 64);
            redirect(CALL_FADE, FN_WAITING, page + 128);
        }
        redirect(CALL_TICK, FN_TICK, page + 96);
        if s.neighbours.is_some() {
            let q = p.add(160);
            q.copy_from([0xff, 0x25, 0, 0, 0, 0].as_ptr(), 6);
            q.add(6)
                .cast::<usize>()
                .write_unaligned(watched as *const () as usize);
            redirect(CALL_ELAPSED, FN_ELAPSED, page + 160);
        }
        if s.seed != 0 {
            let mut jump = vec![0xffu8, 0x25, 0, 0, 0, 0];
            jump.extend((new_seed as *const () as usize).to_le_bytes());
            patch(base + FN_NEW_SEED, &[0x48, 0x89, 0x5c, 0x24, 0x10], &jump);
            jump.truncate(6);
            jump.extend((milliseconds as *const () as usize).to_le_bytes());
            patch(
                base + FN_MILLISECONDS,
                &[0x40, 0x53, 0x48, 0x83, 0xec, 0x20],
                &jump,
            );
            patch(
                base + IMPORT_TIME,
                &[],
                &(calendar as *const () as usize).to_le_bytes(),
            );
            emblems(base);
        }
    }
    *LOG.lock().unwrap() = Some(BufWriter::new(
        File::create(format!(r"{DIR}\ticks.bin")).unwrap(),
    ));
    *POLLS.lock().unwrap() = Some(BufWriter::new(
        File::create(format!(r"{DIR}\polls.csv")).unwrap(),
    ));
    note!(
        "Reference hooks ready at {base:x}, fixed step {}, end tick {}",
        s.fixed_step as u8,
        s.end_tick
    );
}

fn tls() -> *const u8 {
    let f: unsafe extern "system" fn() -> *const u8 =
        unsafe { std::mem::transmute(TLS.load(Acquire)) };
    unsafe { f() }
}

/// The engine's own answer, unchanged. It is only written down beside the real clock.
extern "system" fn watched() -> f32 {
    let f: unsafe extern "system" fn() -> f32 =
        unsafe { std::mem::transmute(BASE.load(Relaxed) + FN_ELAPSED) };
    let step = unsafe { f() };
    crate::neighbours::step(TICK.load(Relaxed), step);
    step
}
/// Real pacing stays (the engine still waits), but the step it gets is exact.
extern "system" fn elapsed() -> f32 {
    let f: unsafe extern "system" fn() -> f32 =
        unsafe { std::mem::transmute(BASE.load(Relaxed) + FN_ELAPSED) };
    let _ = unsafe { f() };
    if FIRST_LOOP.load(Acquire) != 0 {
        if !ONE_DRAWS.swap(true, AcqRel) {
            // This pass loaded the level. It began with two threads, so it plays
            // tick 1 but draws nothing. The next pass draws both steps.
            draw_on_main_thread();
        } else if OWED.swap(true, AcqRel) {
            keep_step();
        }
    }
    LOOPS.fetch_add(1, Relaxed);
    1.0 / 60.0
}
/// The last thing before play is the loading screen's fade. It draws a frame
/// whenever 14 real milliseconds have passed, for two seconds. Here every pass
/// is one frame and 1/60 s, and the fixed clock starts at the first one.
extern "system" fn fade() {
    let base = BASE.load(Relaxed);
    if FIRST_LOOP.load(Acquire) == 0 {
        start_clock();
        // The particle timer added up every pass of loading.
        let timer = unsafe { tls().add(TLS_PARTICLES).cast::<*mut u8>().read() };
        if timer.is_null() {
            fail!(69, "No particle timer at the fade")
        }
        unsafe {
            timer
                .add(0x1e004)
                .cast::<[f32; 2]>()
                .write_unaligned([0.0; 2]);
            ((base + LAST_DRAWN) as *mut u32).write(1);
            ((base + FADE_BEGAN) as *mut u32).write(milliseconds());
        }
    }
    fade_frame(base)
}
/// With two threads, play and drawing race for the same random numbers for
/// effects. While it loads, the engine draws on the main thread, but gives that
/// back when the fade is over. Its own request to stay on one thread (ONE_THREAD)
/// is only read at the end of a pass: tick 1 would still be handed to the other
/// thread and then thrown away. So this takes over at once, before tick 1, with
/// the engine's own function, and leaves the request on so that it stays so.
///
/// The ring picks a slot by the number of frames put in, which depends on how
/// long loading took. Nothing waits in it now and only this thread may use it,
/// so both counts start again from 0, as in a new ring.
///
/// Owning the drawing also shows this thread the engine's private drawing memory
/// (34 more blocks, in two areas of their own). That is not game state and it
/// would change where other blocks seem to end, so the state is listed first.
fn draw_on_main_thread() {
    let base = BASE.load(Relaxed);
    let at = |place: usize| unsafe { &*((base + place) as *const AtomicU32) };
    let take: unsafe extern "system" fn() -> u32 =
        unsafe { std::mem::transmute(base + FN_TAKE_DRAWING) };
    survey(tls());
    at(ONE_THREAD).fetch_or(2, AcqRel);
    let taken = unsafe { take() };
    let (mode, put, out) = (
        at(DRAW_THREAD).load(Acquire),
        at(RING + RING_IN).load(Acquire),
        at(RING + RING_OUT).load(Acquire),
    );
    let ready = RING_READY.map(|slot| at(RING + slot).load(Acquire));
    if taken != 3 || mode != 0 || put != out || ready != [0; 2] {
        fail!(
            68,
            "Drawing not taken over: result {taken}, mode {mode}, frames {put}/{out}, waiting {ready:?}"
        )
    }
    at(RING + RING_IN).store(0, Release);
    at(RING + RING_OUT).store(0, Release);
    note!(
        "Main thread draws from loop {}, ring count {put} -> 0",
        LOOPS.load(Relaxed)
    );
}
fn fade_frame(base: usize) {
    LOOPS.fetch_add(1, Relaxed);
    let draw: unsafe extern "system" fn() = unsafe { std::mem::transmute(base + FN_WAITING) };
    unsafe { draw() };
    if unsafe { ((base + LAST_DRAWN) as *const u32).read_volatile() } == milliseconds() {
        keep_step()
    } else {
        note!("The fade drew nothing at pass {}", LOOPS.load(Relaxed))
    }
}
/// Drawing uses up random numbers for effects, so every pass must have shown its
/// own frame before the next one starts. A frame that never comes is reported.
fn keep_step() {
    let frames = &game().frames;
    let want = EXPECTED.fetch_add(1, Relaxed) + 1;
    let start = Instant::now();
    while frames.load(Acquire) < want {
        if SHUTDOWN.load(Acquire) || start.elapsed() > Duration::from_secs(2) {
            EXPECTED.store(frames.load(Acquire), Relaxed);
            note!(
                "No frame came after tick {}: {} so far",
                TICK.load(Relaxed),
                MISSED.fetch_add(1, Relaxed) + 1
            );
            break;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}
/// The fixed clock starts when the level is loaded. A frame still being drawn may finish first.
fn start_clock() {
    let frames = &game().frames;
    let (mut last, mut since) = (frames.load(Acquire), Instant::now());
    let start = since;
    while since.elapsed() < Duration::from_millis(250) {
        if start.elapsed() > Duration::from_secs(5) {
            fail!(66, "Frames never paused, so the clock cannot start cleanly")
        }
        std::thread::sleep(Duration::from_millis(1));
        let now = frames.load(Acquire);
        if now != last {
            (last, since) = (now, Instant::now())
        }
    }
    EXPECTED.store(last, Relaxed);
    FIRST_LOOP.store(LOOPS.load(Relaxed), Release);
    note!(
        "Fixed clock from loop {}, frame {last}",
        LOOPS.load(Relaxed)
    );
}

/// True when an address leads to real memory. Remembered per 64 KB.
fn mapped(v: usize, known: &mut HashMap<usize, bool>) -> bool {
    if !(0x1_0000_0000..0x7fff_ffff_0000).contains(&v) {
        return false;
    }
    *known.entry(v >> 16).or_insert_with(|| {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        let n = unsafe { VirtualQuery(Some(v as _), &mut m, size_of_val(&m)) };
        n != 0 && m.State == MEM_COMMIT
    })
}
/// macOS places memory differently in every run, so each block is hashed three
/// ways: 0 = every byte as it is; 1 = addresses in the engine or the state
/// memory count by their place there; 2 = any other real address also counts,
/// by its low 16 bits, which do not move. Two numbers side by side can look
/// like an address in one run only, so a block is the same if any view agrees.
fn hash<const VIEW: u8>(at: usize, len: usize, known: &mut HashMap<usize, bool>) -> u64 {
    const K: [u64; 4] = [
        0x9e37_79b9_7f4a_7c15,
        0xc2b2_ae3d_27d4_eb4f,
        0x1656_67b1_9e37_79f9,
        0xd6e8_feb8_6659_fd93,
    ];
    let image = BASE.load(Relaxed);
    let (low, size) = (STATE[0].load(Relaxed), STATE[1].load(Relaxed));
    let mut h = [len as u64 ^ K[0], K[1], K[2], K[3]];
    let word = |i: usize| unsafe { u64::from((at as *const u32).add(i).read_unaligned()) };
    let (words, mut i) = (len / 4, 0);
    while i < words {
        let mut v = word(i);
        let mut step = 1;
        // Only a high half that can belong to an address is worth a look.
        if VIEW > 0 && i + 1 < words {
            let high = word(i + 1);
            if (1..0x8000).contains(&high) {
                let a = (high << 32 | v) as usize;
                if a.wrapping_sub(image) < IMAGE {
                    v = 0xe000_0000_0000_0000 | (a - image) as u64;
                    step = 2;
                } else if a.wrapping_sub(low) < size {
                    v = 0xd000_0000_0000_0000 | (a - low) as u64;
                    step = 2;
                } else if VIEW > 1 && mapped(a, known) {
                    v = 0xf000_0000_0000_0000 | (a & 0xffff) as u64;
                    step = 2;
                }
            }
        }
        let n = i & 3;
        h[n] = (h[n] ^ v ^ (i as u64) << 40)
            .wrapping_mul(K[n])
            .rotate_left(29);
        i += step;
    }
    for i in words * 4..len {
        h[0] = (h[0] ^ u64::from(unsafe { *(at as *const u8).add(i) })).wrapping_mul(K[0]);
    }
    let mut r = h[0];
    for n in 1..4 {
        r = (r ^ h[n]).wrapping_mul(K[n]);
        r ^= r >> 31
    }
    r
}

fn region(at: usize) -> Option<(usize, usize, u32)> {
    let mut m = MEMORY_BASIC_INFORMATION::default();
    let n = unsafe { VirtualQuery(Some(at as _), &mut m, size_of_val(&m)) };
    (n != 0 && m.State == MEM_COMMIT && m.Protect.0 & 0x66 != 0).then(|| {
        (
            m.AllocationBase as usize,
            m.BaseAddress as usize + m.RegionSize,
            m.Protect.0,
        )
    })
}

/// Every thread-local slot points at one block of game state. The blocks lie
/// next to each other, so sorted neighbours give each block's length.
fn survey(t: *const u8) {
    let mut found = vec![];
    let mut out = String::new();
    for i in 0..SLOTS {
        let p = unsafe { t.cast::<usize>().add(i).read() };
        if p > 0x10000
            && p < 0x7fff_ffff_0000
            && let Some((base, end, prot)) = region(p)
        {
            found.push((p, i, base, end));
            out += &format!("{:#x},{p:#x},{base:#x},{end:#x},{prot:#x}\n", i * 8);
        }
    }
    found.sort();
    let mut blocks = vec![];
    for (n, &(p, i, base, end)) in found.iter().enumerate() {
        let next = found[n + 1..]
            .iter()
            .find(|f| f.0 > p && f.2 == base)
            .map_or(end, |f| f.0);
        // The last block has no neighbour to end it. Its known part is small.
        let limit = if next == end { 4096 } else { 32 << 20 };
        let len = (next.min(end) - p).min(limit);
        blocks.push((i, p, len));
    }
    blocks.sort();
    let mut list = String::from("slot,address,length\n");
    for &(i, p, len) in &blocks {
        list += &format!("{:#x},{p:#x},{len}\n", i * 8);
    }
    let globals = unsafe { t.add(0x48).cast::<usize>().read() };
    if let Some((base, end, _)) = region(globals) {
        STATE[0].store(base, Relaxed);
        STATE[1].store(end - base, Relaxed);
        list += &format!("# state memory {base:#x} to {end:#x}\n");
    }
    let _ = std::fs::write(format!(r"{DIR}\slots.csv"), out);
    let _ = std::fs::write(format!(r"{DIR}\blocks.csv"), list);
    *BLOCKS.lock().unwrap() = blocks;
}

/// Looks up the engine's own determinism commands in the loaded image. A command
/// whose handler is the shared empty one (it drops the command number and returns
/// 0) was compiled out of this release.
fn built_in_checks(base: usize) {
    const TABLE: [(usize, &str); 6] = [
        (
            0x7d8938,
            "determinism_debug_manager_enable_game_state_checksum",
        ),
        (
            0x7d8678,
            "determinism_debug_manager_enable_log_file_comparision_on_oos",
        ),
        (0x7d8b08, "determinism_debug_manager_enable_logging"),
        (0x7d85d8, "determinism_log_compare_log_files"),
        (0x7d8768, "saved_film_manager_should_record_film_default"),
        (0x7d6b98, "saved_film_set_repro_mode"),
    ];
    // mov ecx, edx; xor edx, edx; jmp return_value
    const EMPTY: [u8; 5] = [0x8b, 0xca, 0x33, 0xd2, 0xe9];
    for (at, expected) in TABLE {
        unsafe {
            let entry = (base + at) as *const usize;
            let name = std::ffi::CStr::from_ptr(entry.read() as *const _).to_string_lossy();
            let handler = entry.add(3).read();
            let empty = *(handler as *const [u8; 5]) == EMPTY;
            note!(
                "Built-in command {name}: handler halo3+{:x}, {}, name {}",
                handler - base,
                if empty { "EMPTY" } else { "has code" },
                if name == expected {
                    "as expected"
                } else {
                    "UNEXPECTED"
                }
            );
        }
    }
}

extern "system" fn tick() {
    let base = BASE.load(Relaxed);
    let f: unsafe extern "system" fn() = unsafe { std::mem::transmute(base + FN_TICK) };
    unsafe { f() };
    let t = tls();
    let read = |slot: usize, at: usize| unsafe {
        let p = t.add(slot).cast::<*const u8>().read();
        if p.is_null() {
            0
        } else {
            p.add(at).cast::<u32>().read_unaligned()
        }
    };
    let now = read(TLS_TIME, 0xc);
    if game().s.end_tick != 0 && now > game().s.end_tick {
        return;
    }
    TICK.store(now, Release);
    if !OPENED.swap(true, AcqRel) {
        if game().s.fixed_step && FIRST_LOOP.load(Acquire) == 0 {
            fail!(67, "The first tick came before the fixed clock")
        }
        // Already done before the first tick, unless the real clock is in use.
        if BLOCKS.lock().unwrap().is_empty() {
            survey(t);
        }
        built_in_checks(base);
        note!("Drawing thread state {}", unsafe {
            ((base + DRAW_THREAD) as *const u32).read_volatile()
        });
        note!(
            "First game tick {now} at loop {}, seeds made {}, thread {}",
            LOOPS.load(Relaxed),
            SEEDS.load(Relaxed),
            unsafe { GetCurrentThreadId() }
        );
    }
    let s = &game().s;
    let blocks = BLOCKS.lock().unwrap();
    // Hashing all of the state every tick would slow down a run that keeps real time.
    if s.neighbours.is_none()
        && let Some(log) = LOG.lock().unwrap().as_mut()
    {
        let head = [
            now,
            read(TLS_SEED, 0),
            unsafe { ((base + LOCAL_SEED) as *const u32).read() },
            LOOPS.load(Relaxed),
            game().frames.load(Relaxed),
            blocks.len() as u32,
        ];
        for v in head {
            let _ = log.write_all(&v.to_le_bytes());
        }
        let mut known = KNOWN.lock().unwrap();
        known.clear();
        for &(_, p, len) in blocks.iter() {
            for view in [
                hash::<0>(p, len, &mut known),
                hash::<1>(p, len, &mut known),
                hash::<2>(p, len, &mut known),
            ] {
                let _ = log.write_all(&view.to_le_bytes());
            }
        }
        if now.is_multiple_of(60) {
            let _ = log.flush();
        }
    }
    if s.dump_ticks.contains(&now) {
        for &(i, p, len) in blocks.iter() {
            let bytes = unsafe { std::slice::from_raw_parts(p as *const u8, len) };
            let _ = std::fs::write(format!(r"{DIR}\state-{now:05}-{:03x}.bin", i * 8), bytes);
        }
        let all = unsafe { std::slice::from_raw_parts((base + DATA) as *const u8, IMAGE - DATA) };
        let _ = std::fs::write(format!(r"{DIR}\engine-{now:05}.bin"), all);
    }
    if s.end_tick != 0 && now >= s.end_tick && !SHUTDOWN.swap(true, AcqRel) {
        note!("Reference end tick {now}");
    }
}

/// The recorded pad for the tick about to run. Rows hold until the next row.
pub fn pad(seat: usize) -> Option<HCPad> {
    let rows = INPUT.get()?;
    let now = TICK.load(Acquire);
    if let Some(log) = POLLS.lock().unwrap().as_mut() {
        let _ = writeln!(log, "{now},{seat},{}", LOOPS.load(Relaxed));
    }
    if now == 0 {
        return Some(HCPad::default());
    }
    let end = rows.partition_point(|r| r.0 <= now);
    Some(
        rows[..end]
            .iter()
            .rev()
            .find(|r| r.1 == seat)
            .map(|r| r.2)
            .unwrap_or_default(),
    )
}

/// The start of the engine's camera block (observer globals) as it is now.
pub fn camera() -> Box<[u8]> {
    const TLS_CAMERA: usize = 0x578;
    let mut out = vec![0; crate::neighbours::CAMERA];
    let blocks = BLOCKS.lock().unwrap();
    if let Some(&(_, p, len)) = blocks.iter().find(|b| b.0 == TLS_CAMERA / 8) {
        let n = len.min(out.len());
        unsafe { out.as_mut_ptr().copy_from(p as *const u8, n) };
    }
    out.into()
}

pub fn finish() {
    for log in [&LOG, &POLLS] {
        if let Some(mut f) = log.lock().unwrap().take() {
            let _ = f.flush();
        }
    }
}
