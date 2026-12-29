//! `IGameEngineHost`: what the engine asks its host, by place in the table. Numbers and answers are those of today's
//! host (`referee/host/src/callbacks.rs`). An entry that has no function there answers 0 here too, and says so once.
use crate::{
    engine::Engine,
    options::{self, FIRST_PLAYER, PICTURE_SIZE},
    session::{Fixed, Session, lock, session},
    text,
};
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, finish, host_fn, loud_stop,
    services::{PadState, blocking},
};
use std::{
    sync::OnceLock,
    sync::atomic::Ordering::*,
    time::{Duration, Instant},
};

const ENTRIES: usize = 256;
const MARK: u64 = u64::from_le_bytes(*b"hn-mcc\0\0");
/// The table's address, the table, then three words of ours: the match, which of the two objects this is, and a mark.
const WORDS: usize = 1 + ENTRIES + 3;
pub(crate) const OBJECT_SIZE: usize = 8 * WORDS;

/// The match an object of ours belongs to, and which of the two it is.
fn owner(this: u64) -> (&'static Session, usize) {
    let known = (this != 0 && this.is_multiple_of(8)).then(|| {
        // SAFETY: the engine passes on the address we gave it; the mark tells if it did not.
        let word = |n: usize| unsafe { (this as *const u64).add(1 + ENTRIES + n).read() };
        (word(2) == MARK).then(|| Some((session(word(0))?, word(1) as usize & 1)))
    });
    match known {
        Some(Some(Some(owner))) => owner,
        _ => loud_stop(&format!("a host function was called with object {this:#x}")),
    }
}
fn of(this: u64) -> &'static Session {
    owner(this).0
}

/// The player with this number, or player 1.
fn player_or_first(s: &Session, id: u64) -> usize {
    let i = id.wrapping_sub(FIRST_PLAYER);
    if i < s.seats() as u64 { i as usize } else { 0 }
}
fn seat(s: &Session, index: i32) -> Option<usize> {
    usize::try_from(index).ok().filter(|&i| i < s.seats())
}

/// Every entry without a function of its own.
unsafe extern "C-unwind" fn quiet<const HIGH: usize, const LOW: usize>(ctx: *mut GuestCtx) {
    // SAFETY: called by game code with the registers of this thread.
    unsafe {
        let (s, table) = owner((*ctx).rcx);
        s.quiet_entry(table * ENTRIES + HIGH * 16 + LOW);
        finish(ctx, 0u64);
    }
}
macro_rules! quiet_row {
    ($($high:literal)*) => { [$(quiet_row!(@ $high; 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15)),*] };
    (@ $high:literal; $($low:literal)*) => { [$(quiet::<$high, $low> as GuestFn),*] };
}
static QUIET: [[GuestFn; 16]; 16] = quiet_row!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);

host_fn! {
    /// A picture is finished.
    fn frame(this: u64) {
        let s = of(this);
        if !s.retire.load(Acquire) {
            s.frames.fetch_add(1, Relaxed);
            return;
        }
        // The match is over and the engine did not notice. This thread draws nothing more.
        blocking(s.parts.turns, || {
            s.parts.graphics.finish();
            s.retired.store(true, Release);
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        })
    }
}
/// The clock of `hn_coop::arrival`: milliseconds since it was first asked for.
fn clock_ms() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_millis() as u64
}

host_fn! {
    fn stage(this: u64, next: i32) {
        if matches!(next, 1 | 9) {
            crate::ahead::pass();
        }
        of(this).change(next);
        hn_coop::arrival::stage(next, clock_ms());
    }
}
host_fn! {
    fn exit(this: u64, reason: i32, message: *const u8) {
        let mut words = Vec::new();
        if !message.is_null() {
            // SAFETY: a text of the engine, read up to its end.
            let letters = (0..300).map(|n| unsafe { message.add(n).read() });
            words.extend(letters.take_while(|&b| b != 0));
        }
        let words = String::from_utf8_lossy(&words).into_owned();
        note!("the engine ends, reason {reason} {words}");
        *lock(&of(this).farewell) = Some((reason, words));
    }
}
host_fn! {
    fn saved_game(this: u64, data: *const u8, len: u32) {
        let s = of(this);
        if data.is_null() {
            return;
        }
        // SAFETY: the engine's own bytes, of this length, which it leaves alone during the call.
        s.keep_saved_game(unsafe { std::slice::from_raw_parts(data, len as usize) });
    }
}
host_fn! {
    fn menu(this: u64, player: i32) {
        let s = of(this);
        if seat(s, player).is_some() {
            s.menu_pressed.store(true, Release);
        }
    }
}
host_fn! { fn events(this: u64) -> u64 { fixed(of(this)).events } }
host_fn! { fn guid(this: u64) -> u64 { fixed(of(this)).guid } }
host_fn! {
    fn layout[ctx](this: u64, layout: u64) {
        let s = of(this);
        // SAFETY: the registers of this thread, which holds the turn, inside a call of the running engine.
        let engine = unsafe { Engine::new(ctx, s.parts.images, 0) };
        s.layout(engine.object(layout));
    }
}
host_fn! { fn progress(this: u64, step: i32, fraction: f32) { of(this).load_progress(step, fraction) } }
host_fn! {
    fn picture(this: u64, out: *mut u8) -> u8 {
        if out.is_null() {
            return 0;
        }
        let settings = options::picture(&of(this).table.settings);
        // SAFETY: the engine's own structure of this size.
        unsafe { out.copy_from_nonoverlapping(settings.as_ptr(), PICTURE_SIZE) };
        1
    }
}
host_fn! {
    fn profile(this: u64, id: u64) -> u64 {
        let s = of(this);
        fixed(s).profiles[player_or_first(s, id)]
    }
}
host_fn! {
    fn input(this: u64, index: i32, out: *mut u8) -> u8 {
        let s = of(this);
        let Some(i) = seat(s, index).filter(|_| !out.is_null()) else {
            return 0;
        };
        let state = controller(s.pad(i));
        // SAFETY: the engine's own structure of this size.
        unsafe { out.copy_from_nonoverlapping(state.as_ptr(), INPUT_SIZE) };
        1
    }
}
host_fn! { fn game_step(_this: u64) -> f32 { 1.0 / 60.0 } }
host_fn! {
    fn rumble(this: u64, index: i32, power: *const [u16; 2]) {
        let s = of(this);
        if let Some(i) = seat(s, index).filter(|_| !power.is_null()) {
            // SAFETY: two motor strengths of the engine.
            let [low, high] = unsafe { power.read_unaligned() };
            s.parts.input.rumble(i, low, high);
        }
    }
}
host_fn! {
    fn folder(this: u64, kind: i32, out: *mut u16, room: u64) -> u8 {
        let s = of(this);
        if out.is_null() || room < 32 || !(0..=32).contains(&kind) {
            return 0;
        }
        match s.folders.kind(s.rules.folder, kind) {
            // SAFETY: the engine gave the room.
            Ok(path) => unsafe { write_text(&path, out, room) }.into(),
            Err(e) => {
                note!("folder {kind}: {e}");
                0
            }
        }
    }
}
host_fn! {
    fn flag(_this: u64, option: i32, out: *mut u8) -> u8 {
        if option != 6 {
            return 0;
        }
        if !out.is_null() {
            // SAFETY: the engine's own byte.
            unsafe { out.write(1) };
        }
        1
    }
}
host_fn! {
    fn string(_this: u64, text: *const u8) -> *const u8 {
        if text.is_null() { c"".as_ptr().cast() } else { text }
    }
}
host_fn! { fn show_text(_this: u64) -> u8 { 1 } }
host_fn! { fn opacity(_this: u64) -> f32 { 1.0 } }
host_fn! {
    /// Who sits at place `index`: their number and name.
    fn name(this: u64, id: *mut u64, out: *mut u16, bytes: i32, index: i32) -> u8 {
        let s = of(this);
        // One who may not join yet is asked for again.
        let Some(i) = seat(s, index).filter(|&i| hn_coop::arrival::may_join(i, clock_ms)) else {
            return 0;
        };
        if !s.players[i].named.swap(true, Relaxed) {
            note!("player {} joins", i + 1);
        }
        // SAFETY: the engine's own places, with the room it says.
        unsafe {
            if !id.is_null() {
                id.write_unaligned(FIRST_PLAYER + i as u64);
            }
            if !out.is_null() && bytes >= 2 {
                write_text(&format!("Player {}", i + 1), out, bytes as u64 / 2);
            }
        }
        1
    }
}
host_fn! { fn colour(_this: u64, _which: i32, argb: u32) -> u32 { argb } }

host_fn! {
    fn letter(this: u64, letter: u16, out: *mut u8, size: i32, scale: f32, font: u64) -> u8 {
        // SAFETY: the engine's own text and room for one letter.
        unsafe { text::letter(&of(this).text, letter, out, size, scale, font) }.into()
    }
}
host_fn! {
    fn letters_texture[ctx](this: u64, page: i32) -> u64 {
        let s = of(this);
        // SAFETY: the registers of this thread, which holds the turn.
        let engine = unsafe { Engine::new(ctx, s.parts.images, 0) };
        text::texture(&s.text, page, engine, s.graphics)
    }
}
host_fn! {
    fn has_letter(this: u64, letter: u16, size: i32, scale: f32, font: u64) -> u8 {
        // SAFETY: the engine's own text.
        unsafe { text::has(&of(this).text, letter, size, scale, font) }.into()
    }
}
host_fn! {
    fn icon(this: u64, letter: u16, size: i32, scale: f32, font: u64, width: i32, height: i32, ascent: i32,
        pixels: *const u8, pitch: i32) -> u8 {
        let picture = text::Icon { width, height, ascent, pixels, pitch };
        // SAFETY: the engine's own text and picture.
        unsafe { text::icon(&of(this).text, letter, size, scale, font, picture) }.into()
    }
}
host_fn! {
    fn letter_heights(this: u64, size: i32, scale: f32, font: u64, above: *mut u16, below: *mut u16) {
        // SAFETY: the engine's own text.
        let (up, down) = unsafe { text::heights(&of(this).text, size, scale, font) };
        // SAFETY: the engine's own numbers.
        unsafe {
            if !above.is_null() {
                above.write_unaligned(up);
            }
            if !below.is_null() {
                below.write_unaligned(down);
            }
        }
    }
}

fn fixed(s: &Session) -> &Fixed {
    s.fixed
        .get()
        .unwrap_or_else(|| loud_stop("the engine asks before its match was set up"))
}

const INPUT_SIZE: usize = 0x130;

/// The engine's input structure: keyboard and mouse at rest, then the controller at the end.
fn controller(pad: PadState) -> [u8; INPUT_SIZE] {
    let mut out = [0; INPUT_SIZE];
    let mut set = |at: usize, v: [u8; 2]| out[0x120 + at..][..2].copy_from_slice(&v);
    set(0, pad.buttons.to_le_bytes());
    set(4, [pad.left_trigger, pad.right_trigger]);
    set(6, pad.left_x.to_le_bytes());
    set(8, pad.left_y.to_le_bytes());
    set(10, pad.right_x.to_le_bytes());
    set(12, pad.right_y.to_le_bytes());
    out
}

/// Writes a text with its end, cut off if it does not fit. Says whether it fitted.
///
/// # Safety
/// `out` has room for `room` units, at least one.
unsafe fn write_text(text: &str, out: *mut u16, room: u64) -> bool {
    let units: Vec<u16> = text.encode_utf16().collect();
    let n = units.len().min(room as usize - 1);
    // SAFETY: the caller's promise.
    unsafe {
        for (i, &unit) in units[..n].iter().enumerate() {
            out.add(i).write_unaligned(unit);
        }
        out.add(n).write_unaligned(0);
    }
    n == units.len()
}

const HOST: &[(usize, GuestFn)] = &[
    (1, frame),
    (3, stage),
    (4, exit),
    (5, saved_game),
    (7, menu),
    (8, menu),
    (10, events),
    (12, layout),
    (23, progress),
    (32, picture),
    (34, profile),
    (36, input),
    (37, input),
    (38, game_step),
    (39, rumble),
    (46, folder),
    (47, folder),
    (51, flag),
    (53, string),
    (61, show_text),
    (62, letter),
    (63, letters_texture),
    (64, has_letter),
    (66, icon),
    (67, letter_heights),
    (69, opacity),
    (88, name),
    (97, colour),
];
const EVENTS: &[(usize, GuestFn)] = &[(147, guid)];

/// Both tables. Named once, so that every match uses the same functions.
fn functions(table: usize) -> &'static [HostFunction] {
    static ALL: OnceLock<[Vec<HostFunction>; 2]> = OnceLock::new();
    &ALL.get_or_init(|| {
        [("IGameEngineHost", HOST), ("events", EVENTS)].map(|(object, ours)| {
            let mut all: Vec<_> = (0..ENTRIES)
                .map(|n| HostFunction {
                    dll: "MCC",
                    name: format!("{object}[{n}]").leak(),
                    call: QUIET[n / 16][n % 16],
                    finished: true,
                })
                .collect();
            for &(slot, call) in ours {
                all[slot].call = call;
            }
            all
        })
    })[table]
}

/// Lays out one of the two objects.
///
/// # Safety
/// `at` has [`OBJECT_SIZE`] bytes that nobody else uses, and the thread holds the turn.
pub(crate) unsafe fn build(at: u64, table: usize, number: u64, s: &Session) {
    let mut words = [0u64; WORDS];
    words[0] = at + 8;
    for (word, function) in words[1..].iter_mut().zip(functions(table)) {
        *word = s.parts.images.address_of(function);
    }
    words[1 + ENTRIES..].copy_from_slice(&[number, table as u64, MARK]);
    // SAFETY: the caller's promise.
    unsafe { (at as *mut [u64; WORDS]).write(words) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_is_where_the_engine_reads_it() {
        let out = controller(PadState {
            buttons: 0x1234,
            left_trigger: 5,
            right_trigger: 6,
            left_x: -2,
            left_y: 3,
            right_x: -4,
            right_y: 0x0708,
        });
        let want = [
            0x34, 0x12, 0, 0, 5, 6, 0xfe, 0xff, 3, 0, 0xfc, 0xff, 8, 7, 0, 0,
        ];
        assert_eq!(out[0x120..], want);
        assert!(out[..0x120].iter().all(|&b| b == 0));
    }

    #[test]
    fn texts_are_cut_to_their_room() {
        let mut out = [9u16; 6];
        // SAFETY: room as stated.
        unsafe {
            assert!(write_text("abc", out.as_mut_ptr(), 4));
            assert_eq!(out, [97, 98, 99, 0, 9, 9]);
            assert!(!write_text("abcd", out.as_mut_ptr(), 3));
        }
        assert_eq!(out, [97, 98, 0, 0, 9, 9]);
    }
}
