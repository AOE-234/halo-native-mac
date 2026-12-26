//! ABI exposed to the local game. Each callback is static for one match.
//! The Win64 calling convention carries the implicit game interface pointer.
use crate::{LOCAL, MCH, MENU_PRESSED, Ptr, engine::Object, fonts, game};
use halo_wire::key::*;
use std::{
    collections::VecDeque,
    ffi::c_char,
    ptr,
    sync::{
        Mutex,
        atomic::{
            AtomicBool,
            Ordering::{AcqRel, Relaxed, Release},
        },
    },
};

#[repr(C)]
struct Interface {
    table: *const usize,
    methods: [usize; 256],
}
impl Interface {
    fn new() -> &'static mut Self {
        let obj = Box::leak(Box::new(Self {
            table: ptr::null(),
            methods: [zero as *const () as usize; 256],
        }));
        obj.table = obj.methods.as_ptr();
        obj
    }
    fn as_ptr(&self) -> Ptr {
        ptr::from_ref(self).cast_mut().cast()
    }
}
static EVENTS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
extern "system" fn zero() -> u64 {
    0
}
extern "system" fn events(_: Ptr) -> Ptr {
    *EVENTS.get().unwrap() as Ptr
}
extern "system" fn guid(_: Ptr) -> *const windows::core::GUID {
    &game().guid
}
extern "system" fn frame(_: Ptr, swap: Ptr, _: *mut u32) {
    game().frame(swap)
}
extern "system" fn state(_: Ptr, next: i32) {
    game().change(next)
}
extern "system" fn exit(_: Ptr, reason: i32, msg: *const c_char) {
    let message = if msg.is_null() {
        String::new()
    } else {
        let mut n = 0;
        while n < 300 && unsafe { *msg.add(n) } != 0 {
            n += 1;
        }
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(msg.cast(), n) }).into_owned()
    };
    note!("Exit {reason} {message}");
    game().reason.store(reason, Release);
}
extern "system" fn pause(_: Ptr, i: i32) {
    if (i as usize) < game().s.seats {
        MENU_PRESSED.store(true, Release)
    }
}
extern "system" fn layout(_: Ptr, obj: Ptr) {
    game().on_layout(Object(obj))
}
extern "system" fn progress(_: Ptr, step: i32, fraction: f32) {
    let g = game();
    let value = if fraction.is_finite() { fraction } else { 0.0 };
    g.status(STEP, step as u32);
    g.status(PERCENT, (value * 100.0).clamp(0.0, 100.0) as u32);
    let a = g.stage.swap(step, AcqRel);
    let b = g.bucket.swap((value * 10.0) as i32, AcqRel);
    if a != step || b != (value * 10.0) as i32 {
        note!("Loading {step} {value:.3}")
    }
}
extern "system" fn roster(_: Ptr, list: *const u8) {
    if list.is_null() {
        return;
    }
    let n = unsafe { list.add(0x210).cast::<i32>().read_unaligned() };
    let g = game();
    g.status(ROSTER, n as u32);
    if g.last_roster.swap(n, AcqRel) != n {
        note!("Roster count {n}")
    }
}
extern "system" fn graphics(_: Ptr, ptr: *mut u8) -> u8 {
    if ptr.is_null() {
        return 0;
    }
    let s = &game().s;
    static SEEN: AtomicBool = AtomicBool::new(false);
    if !SEEN.swap(true, Relaxed) {
        note!(
            "Video settings {}x{} quality {}, limit {}, sync {}",
            s.width,
            s.height,
            s.quality,
            s.hz,
            s.sync
        )
    }
    let buffer = unsafe { std::slice::from_raw_parts_mut(ptr, 0x170) };
    buffer.fill(0);
    buffer[..4].copy_from_slice(&s.width.to_le_bytes());
    buffer[4..8].copy_from_slice(&s.height.to_le_bytes());
    buffer[8..16].fill(s.quality);
    buffer[16] = 1;
    buffer[17] = 1;
    buffer[19] = 1;
    buffer[20] = s.sync;
    buffer[21] = u8::from(s.hz == 120);
    1
}
extern "system" fn profile(_: Ptr, id: u64) -> Ptr {
    let g = game();
    let delta = id.wrapping_sub(LOCAL) as usize;
    let i = if delta < g.s.seats { delta } else { 0 };
    if g.seats[i].profiles.fetch_add(1, Relaxed) == 0 {
        note!("Profile {} read", i + 1)
    }
    g.profile[i] as Ptr
}
// Slot 116. The engine retains these pointers. Supply stable, distinct
// storage per local player for this single-match process, as with profiles.
extern "system" fn gamepad_layout(_: Ptr, id: u64) -> Ptr {
    static MAPS: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
    let maps = MAPS.get_or_init(|| {
        std::array::from_fn(|_| Box::into_raw(Box::new(crate::controller_map::halo2())) as usize)
    });
    let i = id.wrapping_sub(LOCAL) as usize;
    maps[if i < game().s.seats { i } else { 0 }] as Ptr
}
extern "system" fn input(_: Ptr, index: i32, data: *mut u8) -> u8 {
    let g = game();
    let i = index as usize;
    if data.is_null() || i >= g.s.seats {
        return 0;
    }
    let pad = g.controller(i);
    unsafe {
        data.write_bytes(0, 0x130);
        data.add(0x120)
            .cast::<halo_wire::HCPad>()
            .write_unaligned(pad);
    }
    1
}
extern "system" fn tick(_: Ptr, _: i32) -> f32 {
    1.0 / 60.0
}
extern "system" fn rumble(_: Ptr, i: i32, power: *const u16) {
    if !power.is_null() && (i as usize) < game().s.seats {
        let packed = unsafe { power.cast::<u32>().read_unaligned() };
        game().status(RUMBLE + i as usize, packed)
    }
}
extern "system" fn folder(_: Ptr, kind: i32, dest: *mut u16, cap: usize) -> u8 {
    if dest.is_null() || cap < 32 || !(0..=32).contains(&kind) {
        return 0;
    }
    let path = format!("C:\\Couch\\{}-{kind}\\", game().s.title);
    if std::fs::create_dir_all(&path).is_err() {
        return 0;
    }
    write_utf16(&path, dest, cap) as u8
}
extern "system" fn asset(_: Ptr, _: i32, path: *mut u8, cap: u32) -> u8 {
    if path.is_null() || !(2..=4096).contains(&cap) || game().s.title != "halo2" {
        return 0;
    }
    unsafe {
        let mut n = 0;
        while n < cap as usize && *path.add(n) != 0 {
            if *path.add(n) == b':' {
                return 0;
            }
            n += 1;
        }
        if n == 0 || n + 4 > cap as usize || matches!(*path, b'/' | b'\\') {
            return 0;
        }
        ptr::copy(path, path.add(3), n + 1);
        ptr::copy_nonoverlapping(b"G:\\".as_ptr(), path, 3);
    }
    1
}
extern "system" fn flag(_: Ptr, option: i32, out: *mut u8, _: *mut u64) -> u8 {
    if option != 6 {
        return 0;
    }
    if !out.is_null() {
        unsafe {
            *out = 1;
        }
    }
    1
}
extern "system" fn string(_: Ptr, text: *const c_char) -> *const c_char {
    if text.is_null() { c"".as_ptr() } else { text }
}
extern "system" fn text(_: Ptr, _: *const u16, _: i32, _: f32, _: *const c_char) -> u8 {
    1
}
extern "system" fn opacity(_: Ptr) -> f32 {
    1.0
}
fn write_utf16(s: &str, dest: *mut u16, cap: usize) -> bool {
    if dest.is_null() || cap == 0 {
        return false;
    }
    let mut n = 0;
    for unit in s.encode_utf16() {
        if n + 1 >= cap {
            unsafe { dest.add(n).write_unaligned(0) };
            return false;
        }
        unsafe { dest.add(n).write_unaligned(unit) };
        n += 1;
    }
    unsafe { dest.add(n).write_unaligned(0) };
    true
}
extern "system" fn name(_: Ptr, uid: *mut u64, dest: *mut u16, cap: i32, index: i32) -> u8 {
    let g = game();
    let i = index as usize;
    if i >= g.s.seats || !g.arrival.present(i, || crate::now_ms() as u64) {
        return 0;
    }
    if g.seats[i].identities.fetch_add(1, Relaxed) == 0 {
        note!("Seat {} assigned", i + 1)
    }
    if !uid.is_null() {
        unsafe {
            uid.write_unaligned(LOCAL + i as u64);
        }
    }
    if !dest.is_null() && cap >= 2 {
        write_utf16(
            ["Player 1", "Player 2", "Player 3", "Player 4"][i],
            dest,
            cap as usize / 2,
        );
    }
    1
}
extern "system" fn color(_: Ptr, _: i32, argb: u32) -> u32 {
    argb
}

// CE and Halo 2 exchange local game packets, entirely within this process.
// The in-memory inbox accepts only this machine and is bounded in both axes.
static INBOX: Mutex<VecDeque<(u32, Vec<u8>)>> = Mutex::new(VecDeque::new());
extern "system" fn submit(_: Ptr, peer: u64, ptr: *const u8, amount: u32, channel: u32) -> i32 {
    if peer != MCH || !(1..=65536).contains(&amount) || ptr.is_null() {
        return -3;
    }
    let mut q = INBOX.lock().unwrap();
    if q.len() >= 256 {
        return -2;
    }
    q.push_back((
        channel,
        unsafe { std::slice::from_raw_parts(ptr, amount as usize) }.to_vec(),
    ));
    amount as i32
}
extern "system" fn receive(_: Ptr, buf: *mut u8, cap: u32, peer: *mut u64, channel: u32) -> i32 {
    if peer.is_null() || buf.is_null() || cap == 0 {
        return 0;
    }
    let mut q = INBOX.lock().unwrap();
    let Some(i) = q.iter().position(|p| p.0 == channel) else {
        return 0;
    };
    let (_, data) = q.remove(i).unwrap();
    let n = data.len().min(cap as usize);
    unsafe {
        data.as_ptr().copy_to_nonoverlapping(buf, n);
        peer.write_unaligned(MCH);
    }
    n as i32
}

pub fn install() -> Ptr {
    fonts::init();
    let ev = Interface::new();
    ev.methods[147] = guid as *const () as usize;
    EVENTS.set(ev.as_ptr() as usize).unwrap();
    let host = Interface::new();
    macro_rules! set {($($i:literal=>$fun:path),+ $(,)?)=>{$(host.methods[$i]=$fun as *const () as usize;)+}}
    set!(1=>frame,3=>state,4=>exit,7=>pause,8=>pause,10=>events,12=>layout,23=>progress,30=>roster,
        32=>graphics,34=>profile,36=>input,37=>input,38=>tick,39=>rumble,46=>folder,47=>folder,
        48=>asset,51=>flag,53=>string,61=>text,62=>fonts::letter,63=>fonts::texture,64=>fonts::has,
        66=>fonts::icon,67=>fonts::metrics,69=>opacity,88=>name,97=>color);
    if game().s.title == "halo2" {
        set!(116=>gamepad_layout);
    }
    if game().s.classic() {
        set!(41=>submit,42=>submit,43=>receive);
    }
    host.as_ptr()
}
