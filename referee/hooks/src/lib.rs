//! The referee's side of the nine hooks in `halo3.toml`: gives Halo 3 the same clock, calendar and random seed as
//! `../host/src/reference.rs` gives the original, and records three things in the folder `HN_REFEREE_DIR/ref`:
//!
//! * `seeds.bin`: two u32 for every game tick, the tick and the simulation seed after it;
//! * `saved.film` and `saved.film.sha256`: the film the engine itself was writing, copied after the last tick;
//! * `frame-TICK.bmp`: the pictures asked for, in the same format as the original's.
//!
//! `../compare_runs.py --native ORIGINAL NATIVE` compares them. Nothing else is recorded.
//!
//! All of these must be set, or the first hook stops the program and names the missing one:
//!
//! | Variable | |
//! | --- | --- |
//! | `HN_REFEREE_DIR` | an existing folder without a recording in it |
//! | `HN_REFEREE_FILMS` | the folder where the engine writes `asq_*.film` or `.temp` (its `autosave`) |
//! | `HN_REFEREE_SEED` | what every new seed becomes, as `--seed` of the original's host |
//! | `HN_REFEREE_END_TICK` | after this tick the recording is closed and the program ends with exit code 0 |
//! | `HN_REFEREE_SHOT_TICKS` | ticks whose picture is saved, such as `300,900,1500`, rising and before the end |
//!
//! **Pictures do not pass through any of the nine places.** Whoever builds the program for recordings hands them over
//! with [`hn_referee_wants_frame`] and [`hn_referee_frame`]. The app the player gets has neither.
//!
//! A hook may run on any thread that holds the turn. The state's lock is never held while game code runs.
#[cfg(not(target_arch = "aarch64"))]
compile_error!("for Apple silicon only");

mod record;

use hn_abi::{
    GuestCtx, HookOriginalFn, Xmm, call_guest, finish,
    hooks::{call_guest_at, hn_thread_environment},
    host_fn, loud_stop,
    memory::image_base,
    stop, thread_block,
};
use record::{Recording, Settings};
use std::{
    sync::{Mutex, MutexGuard, OnceLock},
    time::Instant,
};

/// Halo 3 is the engine, and the engine is image 0.
const BASE: u64 = image_base(0);

// Where the three replaced calls return to.
const AFTER_ELAPSED: u64 = 0xb2755;
const AFTER_TICK: u64 = 0xef0ae;
const AFTER_FADE: u64 = 0x12f24c;
/// Where the engine draws the second of the two random numbers of a default emblem.
const AFTER_EMBLEM: u64 = 0x2d9721;
const TAKE_DRAWING: u64 = 0xb1778;

// The engine's own variables, as in reference.rs.
const TLS_INDEX: u64 = 0xa39f9c;
const RING: u64 = 0x21b5ca8;
const RING_READY: [u64; 2] = [0xc, 0x24];
const RING_IN: u64 = 0x68;
const RING_OUT: u64 = 0x6c;
const ONE_THREAD: u64 = 0x1e434a8;
const DRAW_THREAD: u64 = 0x8ddf18;
const FADE_BEGAN: u64 = 0xa65a5c;
const LAST_DRAWN: u64 = 0x20b9768;

// Places in the engine's block for a thread that hold the address of something.
const TLS_TIME: usize = 0xc8;
const TLS_SEED: usize = 0x550;
const TLS_PARTICLES: usize = 0x4f0;

/// 24 December 2026, 12:00 UTC.
const NOON: i64 = 1_798_113_600;
/// The engine's milliseconds when its clock is first held still.
const START: u32 = 30_000;

struct State {
    began: Option<Instant>,
    /// Passes of the main loop, counting each picture of the fade as one.
    loops: u32,
    /// The pass at which the fixed clock began: the first picture of the fade.
    first: Option<u32>,
    main_thread_draws: bool,
    srand: Option<HookOriginalFn>,
    recording: Option<Recording>,
}

static STATE: Mutex<State> = Mutex::new(State {
    began: None,
    loops: 0,
    first: None,
    main_thread_draws: false,
    srand: None,
    recording: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|_| loud_stop("referee: a thread stopped inside a hook"))
}

fn settings() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        Settings::read(|name| std::env::var(name).ok())
            .unwrap_or_else(|why| loud_stop(&format!("referee: {why}")))
    })
}

/// A u32 of the engine's own variables.
///
/// # Safety
/// The engine is loaded and this thread holds the turn.
unsafe fn read(place: u64) -> u32 {
    // SAFETY: the caller's promise; every place used here lies inside the image.
    unsafe { ((BASE + place) as *const u32).read_volatile() }
}
/// # Safety
/// As for [`read`].
unsafe fn write(place: u64, value: u32) {
    // SAFETY: as for `read`.
    unsafe { ((BASE + place) as *mut u32).write_volatile(value) }
}

/// Stops unless the call came from the place in `halo3.toml`: every address above depends on it.
///
/// # Safety
/// `ctx` is as it was when the hook began.
unsafe fn called_from(ctx: *const GuestCtx, place: u64, what: &str) {
    // SAFETY: `[rsp]` holds the return address when a function begins.
    let back = unsafe { ((*ctx).rsp as *const u64).read() };
    if back != BASE + place {
        loud_stop(&format!(
            "referee: {what} was called from {back:#x}, not from halo3+{place:x}"
        ))
    }
}

/// What one of the addresses in the engine's thread block leads to.
///
/// # Safety
/// The engine is loaded and this is its main thread.
unsafe fn of_thread(slot: usize, what: &str) -> *mut u8 {
    // SAFETY: the caller's promise.
    let found = unsafe {
        hn_thread_block(read(TLS_INDEX))
            .add(slot)
            .cast::<*mut u8>()
            .read()
    };
    if found.is_null() {
        loud_stop(&format!("referee: this thread has no {what}"))
    }
    found
}

/// The engine's milliseconds: real until the level is loaded, because loading needs that, then 1/60 s for each pass.
fn milliseconds(s: &mut State) -> u32 {
    let real = s.began.get_or_insert_with(Instant::now).elapsed();
    match s.first {
        None => u32::try_from(real.as_millis()).map_or(START, |ms| ms.min(START)),
        Some(first) => START + (u64::from(s.loops.wrapping_sub(first)) * 1000 / 60) as u32,
    }
}

/// See the function of this name in reference.rs: from tick 1 on, the main thread draws, so that play and drawing do
/// not race for random numbers, and the ring that hands pictures over counts from 0.
///
/// # Safety
/// The engine's main thread, between two passes.
unsafe fn draw_on_main_thread(ctx: *mut GuestCtx) {
    // SAFETY: the caller's promise. The function takes no arguments and gives a u32.
    let (taken, mode, put, out, ready) = unsafe {
        write(ONE_THREAD, read(ONE_THREAD) | 2);
        (
            call_guest_at(ctx, BASE + TAKE_DRAWING, &[]) as u32,
            read(DRAW_THREAD),
            read(RING + RING_IN),
            read(RING + RING_OUT),
            RING_READY.map(|slot| read(RING + slot)),
        )
    };
    if taken != 3 || mode != 0 || put != out || ready != [0; 2] {
        loud_stop(&format!(
            "referee: drawing not taken over: result {taken}, mode {mode}, frames {put}/{out}, waiting {ready:?}"
        ))
    }
    // SAFETY: as above.
    unsafe {
        write(RING + RING_IN, 0);
        write(RING + RING_OUT, 0);
    }
}

host_fn! {
    /// Seconds since the last pass. The engine still waits as long as it wants to, but the step it gets is exact.
    native pub fn hn_hook_0(ctx: *mut GuestCtx, original: HookOriginalFn) {
        settings();
        // SAFETY: the converter passes the current registers and the function that belongs here. After it has returned,
        // the registers a function may change are free for the call below, and xmm0 is the result.
        unsafe {
            called_from(ctx, AFTER_ELAPSED, "the step of a pass");
            original(ctx);
            let take_over = {
                let mut s = state();
                let now = s.first.is_some() && !s.main_thread_draws;
                s.main_thread_draws |= now;
                now
            };
            if take_over {
                draw_on_main_thread(ctx);
            }
            state().loops += 1;
            (*ctx).xmm[0] = Xmm::from_f32(1.0 / 60.0);
        }
    }
}

host_fn! {
    /// One game tick, and then the record of it.
    native pub fn hn_hook_1(ctx: *mut GuestCtx, original: HookOriginalFn) {
        let settings = settings();
        // SAFETY: as above.
        let (tick, seed) = unsafe {
            called_from(ctx, AFTER_TICK, "a game tick");
            original(ctx);
            (
                of_thread(TLS_TIME, "game time").add(0xc).cast::<u32>().read_unaligned(),
                of_thread(TLS_SEED, "simulation seed").cast::<u32>().read_unaligned(),
            )
        };
        let mut s = state();
        if s.first.is_none() {
            loud_stop("referee: the first tick came before the fixed clock")
        }
        let made = s.recording.get_or_insert_with(|| {
            Recording::begin(settings).unwrap_or_else(|why| loud_stop(&format!("referee: {why}")))
        });
        if tick <= settings.end_tick
            && let Err(why) = made.tick(tick, seed)
        {
            loud_stop(&format!("referee: {why}"))
        }
        if tick >= settings.end_tick {
            match made.end(settings) {
                Ok(()) => stop(0, &format!("referee: recording finished at tick {tick}")),
                Err(why) => loud_stop(&format!("referee: {why}")),
            }
        }
    }
}

host_fn! {
    /// One picture of the loading screen's fade, the last thing before play. The original draws one whenever 14 real
    /// milliseconds have passed; here each pass is one picture and 1/60 s, and the fixed clock starts at the first.
    native pub fn hn_hook_2(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: as above. The fade runs on the main thread, and nothing here changes the game's registers.
        unsafe {
            called_from(ctx, AFTER_FADE, "the loading screen's fade");
            {
                let mut s = state();
                if s.first.is_none() {
                    s.first = Some(s.loops);
                    // The particle timer added up every pass of loading.
                    of_thread(TLS_PARTICLES, "particle timer")
                        .add(0x1e004)
                        .cast::<[f32; 2]>()
                        .write_unaligned([0.0; 2]);
                    write(LAST_DRAWN, 1);
                    write(FADE_BEGAN, milliseconds(&mut s));
                }
                s.loops += 1;
            }
            original(ctx)
        }
    }
}

host_fn! {
    /// Every seed the engine makes from the clock becomes the chosen one.
    native pub fn hn_hook_3(ctx: *mut GuestCtx, _original: HookOriginalFn) {
        // SAFETY: the registers are as they were when the function began.
        unsafe { finish(ctx, settings().seed) }
    }
}

host_fn! {
    native pub fn hn_hook_4(ctx: *mut GuestCtx, _original: HookOriginalFn) {
        let now = milliseconds(&mut state());
        // SAFETY: as above.
        unsafe { finish(ctx, now) }
    }
}

host_fn! {
    /// `_time64`: the calendar stands still.
    native pub fn hn_hook_5(ctx: *mut GuestCtx, _original: HookOriginalFn) {
        // SAFETY: as above; rcx is null or a place for the result.
        unsafe {
            let out = (*ctx).rcx as *mut i64;
            if !out.is_null() {
                out.write_unaligned(NOON)
            }
            finish(ctx, NOON)
        }
    }
}

host_fn! {
    /// The main thread takes over drawing. Only called by the referee, never changed.
    native pub fn hn_hook_6(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: passed on as given.
        unsafe { original(ctx) }
    }
}

host_fn! {
    /// `srand`, unchanged. The engine calls it before every emblem.
    native pub fn hn_hook_7(ctx: *mut GuestCtx, original: HookOriginalFn) {
        state().srand = Some(original);
        // SAFETY: passed on as given.
        unsafe { original(ctx) }
    }
}

host_fn! {
    /// `rand`, unchanged. While the engine loads it seeds these numbers with the calendar and draws a default emblem.
    /// The original's recorder can only repeat that afterwards and leaves the numbers freshly seeded (`emblems()` in
    /// reference.rs), so the same is done here.
    native pub fn hn_hook_8(ctx: *mut GuestCtx, original: HookOriginalFn) {
        // SAFETY: passed on as given; `[rsp]` is the return address. `srand` belongs to the same C runtime and takes
        // one number. The result of `rand` is put back after it.
        unsafe {
            let back = ((*ctx).rsp as *const u64).read();
            original(ctx);
            let again = {
                let s = state();
                if back == BASE + AFTER_EMBLEM && s.loops == 0 { s.srand } else { None }
            };
            if let Some(srand) = again {
                let drawn = (*ctx).rax;
                call_guest(ctx, srand, &[NOON as u64]);
                (*ctx).rax = drawn;
            }
        }
    }
}

host_fn! {
    /// The engine's own data for the current thread, as in `hn-hooks-default`.
    native pub fn hn_thread_block(index: u32) -> *mut u8 {
        // SAFETY: only reads a variable of this thread.
        let environment = unsafe { hn_thread_environment() };
        if environment.is_null() {
            loud_stop("hn_thread_block: this thread was never given a thread environment")
        }
        // SAFETY: `set_thread_environment` was given a valid block.
        unsafe { thread_block(environment, index) }
    }
}

/// Whether the picture that shows game tick `tick` has to be handed over. Any thread, with or without the turn. True
/// until it, or a later one, was handed over: as in the original, a picture is due at the first frame at or after its
/// tick.
#[unsafe(no_mangle)]
pub extern "C" fn hn_referee_wants_frame(tick: u32) -> bool {
    state().recording.as_ref().is_some_and(|r| r.wants(tick))
}

/// Saves a finished picture: `height` rows of `row_bytes`, four bytes for each pixel, blue first, or red first if `rgba`.
/// Does nothing if it was not wanted. Any thread, with or without the turn.
///
/// # Safety
/// `pixels` leads to `height * row_bytes` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hn_referee_frame(
    tick: u32,
    width: u32,
    height: u32,
    row_bytes: usize,
    pixels: *const u8,
    rgba: bool,
) {
    let row = width as usize * 4;
    if pixels.is_null() || width == 0 || height == 0 || width.max(height) > 16384 || row_bytes < row
    {
        loud_stop(&format!(
            "referee: not a picture: {width} x {height}, {row_bytes} bytes in a row"
        ))
    }
    let mut s = state();
    let Some(recording) = s.recording.as_mut().filter(|r| r.wants(tick)) else {
        return;
    };
    // SAFETY: the caller's promise.
    let all = unsafe { std::slice::from_raw_parts(pixels, height as usize * row_bytes) };
    let rows = all.chunks_exact(row_bytes).map(|line| &line[..row]);
    if let Err(why) = recording.frame(tick, width, height, rows, rgba) {
        loud_stop(&format!("referee: {why}"))
    }
}
