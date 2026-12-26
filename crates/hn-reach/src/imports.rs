//! The Windows functions `haloreach.dll` imports that `halo3.dll` and its files do not, and that `hn-win32` does not
//! have. Already there: `cos`, `HeapReAlloc` and `HeapSize`; `setjmp` and `longjmp` are `hn-eh`'s. `BinkPause` comes from
//! the converted `bink2w64.dll`. Nothing here opens a connection.
//!
//! The program hands [`table`] to `hn_win32::provide`. Wide-character file functions turn the name into ordinary text
//! and call `hn-win32`'s function, so its rule that the game writes only in the player's folder holds for them too.
use hn_abi::{GuestCtx, GuestFn, HostFunction, call_guest, host_fn, host_table, loud_stop};
use std::cell::Cell;
use std::ffi::{CStr, c_char};
use std::sync::OnceLock;

/// What is called in `hn-win32`.
const NEEDED: [&str; 14] = [
    "SetLastError",
    "_errno",
    "getenv",
    "malloc",
    "__stdio_common_vsprintf",
    "CreateDirectoryA",
    "DeleteFileA",
    "GetFileAttributesA",
    "GetFileAttributesExA",
    "MoveFileExA",
    "RemoveDirectoryA",
    "SetFileAttributesA",
    "FreeLibrary",
    "ExitThread",
];
static BASE: OnceLock<Vec<HostFunction>> = OnceLock::new();

/// Calls a function of `hn-win32`.
///
/// # Safety
/// `ctx` belongs to this thread and has a game stack with room, and `args` fit the function.
unsafe fn base(ctx: *mut GuestCtx, name: &str, args: &[u64]) -> u64 {
    let Some(function) = BASE
        .get()
        .and_then(|all| all.iter().find(|f| f.name == name))
    else {
        loud_stop(&format!("hn-reach: {name} was not handed in"))
    };
    // SAFETY: the caller's promise.
    unsafe { call_guest(ctx, function.call, args) }
}

/// # Safety
/// As for [`base`].
unsafe fn set_errno(ctx: *mut GuestCtx, error: i32) {
    // SAFETY: `_errno` gives the address of this thread's number.
    unsafe {
        let at = base(ctx, "_errno", &[]) as *mut i32;
        at.write(error);
    }
}

// ---------------------------------------------------------------- numbers and text

fn digits(mut value: u64, radix: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(value % radix) as usize]);
        value /= radix;
        if value == 0 {
            break;
        }
    }
    out.reverse();
    out
}

/// The text `_i64toa_s` writes. A minus sign only in base ten; other bases show the bits.
fn number_text(value: i64, radix: u32) -> Vec<u8> {
    if !(2..=36).contains(&radix) {
        loud_stop("a number in an impossible base");
    }
    let negative = radix == 10 && value < 0;
    let bits = if negative {
        value.unsigned_abs()
    } else {
        value as u64
    };
    let mut text = digits(bits, radix.into());
    if negative {
        text.insert(0, b'-');
    }
    text
}

/// Windows ends the program for a buffer that is too small; so do we, by name.
fn number_into<T: Copy + From<u8>>(value: i64, to: *mut T, room: usize, radix: u32) -> i32 {
    let text = number_text(value, radix);
    if to.is_null() || text.len() >= room {
        loud_stop("a number that does not fit its buffer");
    }
    for (i, byte) in text.into_iter().chain([0]).enumerate() {
        // SAFETY: the game's buffer of `room` characters.
        unsafe { to.add(i).write(byte.into()) };
    }
    0
}

host_fn! { fn _i64toa_s(value: i64, to: *mut u8, room: usize, radix: u32) -> i32 { number_into(value, to, room, radix) } }
host_fn! { fn _i64tow_s(value: i64, to: *mut u16, room: usize, radix: u32) -> i32 { number_into(value, to, room, radix) } }
host_fn! {
    fn _itow_s(value: i32, to: *mut u16, room: usize, radix: u32) -> i32 {
        // A 32-bit number's bits, not a 64-bit one's, in bases other than ten.
        let value = if radix == 10 { i64::from(value) } else { i64::from(value as u32) };
        number_into(value, to, room, radix)
    }
}

/// `strtoll` of the C locale: the value, how many bytes were read, and whether it did not fit.
fn parse_i64(text: &[u8], radix: u32) -> (i64, usize, bool) {
    let mut at = text
        .iter()
        .take_while(|&&b| b == b' ' || (9..=13).contains(&b))
        .count();
    let negative = text.get(at) == Some(&b'-');
    if matches!(text.get(at), Some(b'+' | b'-')) {
        at += 1;
    }
    let hex = matches!(text.get(at..at + 3), Some([b'0', b'x' | b'X', d]) if d.is_ascii_hexdigit());
    let radix = match radix {
        0 | 16 if hex => {
            at += 2;
            16
        }
        0 if text.get(at) == Some(&b'0') => 8,
        0 => 10,
        r => r,
    };
    let (start, mut value) = (at, Some(0u64));
    while let Some(d) = text.get(at).and_then(|&b| char::from(b).to_digit(radix)) {
        value = value
            .and_then(|v| v.checked_mul(radix.into()))
            .and_then(|v| v.checked_add(d.into()));
        at += 1;
    }
    if at == start {
        return (0, 0, false);
    }
    let limit = i64::MAX as u64 + u64::from(negative);
    match value.filter(|&v| v <= limit) {
        Some(v) if negative => ((v as i64).wrapping_neg(), at, false),
        Some(v) => (v as i64, at, false),
        None => (if negative { i64::MIN } else { i64::MAX }, at, true),
    }
}

host_fn! {
    fn _strtoi64[ctx](text: *const c_char, end: *mut *const u8, radix: u32) -> i64 {
        if text.is_null() || radix == 1 || radix > 36 {
            loud_stop("_strtoi64 with a bad argument");
        }
        // SAFETY: the game's string and, if given, its place for the end; a host function's own registers.
        unsafe {
            let (value, read, too_big) = parse_i64(CStr::from_ptr(text).to_bytes(), radix);
            if !end.is_null() {
                end.write_unaligned(text.cast::<u8>().add(read));
            }
            if too_big {
                set_errno(ctx, 34);
            }
            value
        }
    }
}

host_fn! { fn _finite(value: f64) -> i32 { value.is_finite().into() } }
host_fn! { fn roundf(value: f32) -> f32 { value.round() } }
host_fn! {
    /// macOS' own. Its last digit may differ from Windows', which matters only for playing films from a PC.
    fn exp(value: f64) -> f64 { value.exp() }
}

/// A string of the game's, without its zero.
///
/// # Safety
/// `text` is a wide string ended by a zero, alive while the result is used.
unsafe fn wide<'a>(text: *const u16) -> &'a [u16] {
    let mut len = 0;
    // SAFETY: the caller's promise.
    unsafe {
        while text.add(len).read() != 0 {
            len += 1;
        }
        std::slice::from_raw_parts(text, len)
    }
}

host_fn! {
    fn wcspbrk(text: *const u16, any: *const u16) -> *const u16 {
        // SAFETY: the game's strings.
        unsafe {
            let any = wide(any);
            match wide(text).iter().position(|c| any.contains(c)) {
                Some(i) => text.add(i),
                None => std::ptr::null(),
            }
        }
    }
}
host_fn! {
    fn wcsspn(text: *const u16, any: *const u16) -> usize {
        // SAFETY: the game's strings.
        unsafe {
            let any = wide(any);
            wide(text).iter().take_while(|c| any.contains(c)).count()
        }
    }
}

host_fn! {
    /// `__stdio_common_vsnprintf_s(options, buffer, size, most, format, locale, arguments)`, on the formatting of
    /// `hn-win32`: option 2 makes it give the whole length and cut what does not fit.
    fn __stdio_common_vsnprintf_s[ctx](
        options: u64, to: *mut u8, room: usize, most: usize, format: u64, locale: u64, list: u64,
    ) -> i32 {
        // SAFETY: a host function's own registers; the game's buffer of `room` bytes.
        unsafe {
            if to.is_null() || room == 0 || format == 0 {
                set_errno(ctx, 22);
                return -1;
            }
            let print = |to: u64, room: u64| {
                base(ctx, "__stdio_common_vsprintf", &[options | 2, to, room, format, locale, list]) as i32
            };
            let need = print(0, 0) as usize;
            let limit = most.min(room - 1);
            if need > limit && most != usize::MAX && most >= room {
                to.write(0);
                set_errno(ctx, 34);
                return -1;
            }
            print(to as u64, limit as u64 + 1);
            if need > limit { -1 } else { need as i32 }
        }
    }
}

host_fn! {
    fn _dupenv_s[ctx](out: *mut *mut u8, count: *mut usize, name: *const c_char) -> i32 {
        if !out.is_null() {
            // SAFETY: the game's place for the output pointer.
            unsafe { out.write_unaligned(std::ptr::null_mut()) };
        }
        if !count.is_null() {
            // SAFETY: the game's place for the output length.
            unsafe { count.write_unaligned(0) };
        }
        if out.is_null() || name.is_null() {
            return 22;
        }
        // SAFETY: a host function's own registers; the game's places for the answer.
        unsafe {
            let value = base(ctx, "getenv", &[name as u64]) as *const c_char;
            if !value.is_null() {
                let value = CStr::from_ptr(value).to_bytes_with_nul();
                let len = value.len();
                let copy = base(ctx, "malloc", &[len as u64]) as *mut u8;
                if copy.is_null() {
                    return 12;
                }
                copy.copy_from_nonoverlapping(value.as_ptr(), len);
                out.write_unaligned(copy);
                if !count.is_null() {
                    count.write_unaligned(len);
                }
            }
        }
        0
    }
}

// ---------------------------------------------------------------- time

/// 1601 to 1970 in Windows' units of 100 ns.
const TO_1970: u64 = 116_444_736_000_000_000;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millisecond: u16,
}

/// The calendar date of a moment, in universal or in this Mac's time.
fn calendar(seconds: i64, millisecond: u16, local: bool) -> Option<SystemTime> {
    let seconds = libc::time_t::from(seconds);
    // SAFETY: an all-zero `tm` is valid, and both functions only write it.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let done = if local {
            libc::localtime_r(&seconds, &mut tm)
        } else {
            libc::gmtime_r(&seconds, &mut tm)
        };
        (!done.is_null()).then_some(tm)?
    };
    Some(SystemTime {
        year: u16::try_from(tm.tm_year + 1900).ok()?,
        month: tm.tm_mon as u16 + 1,
        weekday: tm.tm_wday as u16,
        day: tm.tm_mday as u16,
        hour: tm.tm_hour as u16,
        minute: tm.tm_min as u16,
        second: tm.tm_sec as u16,
        millisecond,
    })
}

fn from_file_time(time: u64) -> Option<SystemTime> {
    let since = i64::try_from(time).ok()? - TO_1970 as i64;
    let millisecond = since.rem_euclid(10_000_000) / 10_000;
    calendar(since.div_euclid(10_000_000), millisecond as u16, false)
}

host_fn! {
    fn FileTimeToSystemTime[ctx](time: *const u64, out: *mut SystemTime) -> i32 {
        // SAFETY: the game's FILETIME and SYSTEMTIME; a host function's own registers.
        unsafe {
            match from_file_time(time.read_unaligned()) {
                Some(date) => {
                    out.write_unaligned(date);
                    1
                }
                None => {
                    base(ctx, "SetLastError", &[87]);
                    0
                }
            }
        }
    }
}

host_fn! {
    fn SystemTimeToTzSpecificLocalTime(zone: u64, universal: *const SystemTime, out: *mut SystemTime) -> i32 {
        if zone != 0 {
            loud_stop("SystemTimeToTzSpecificLocalTime for another time zone");
        }
        // SAFETY: the game's two SYSTEMTIMEs.
        unsafe {
            let u = universal.read_unaligned();
            let mut tm: libc::tm = std::mem::zeroed();
            tm.tm_year = i32::from(u.year) - 1900;
            tm.tm_mon = i32::from(u.month) - 1;
            tm.tm_mday = u.day.into();
            tm.tm_hour = u.hour.into();
            tm.tm_min = u.minute.into();
            tm.tm_sec = u.second.into();
            let moment = libc::timegm(&mut tm);
            match calendar(moment, u.millisecond, true) {
                Some(date) => {
                    out.write_unaligned(date);
                    1
                }
                None => 0,
            }
        }
    }
}

host_fn! { fn _difftime64(end: i64, start: i64) -> f64 { (end - start) as f64 } }

host_fn! {
    /// Seconds west of universal time, without summer time.
    fn _get_timezone(out: *mut i32) -> i32 {
        if out.is_null() {
            return 22;
        }
        // SAFETY: plain calls that fill values of ours; the game's place for the answer.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&now, &mut tm);
            for month in [0, 6] {
                tm.tm_mon = month;
                tm.tm_mday = 1;
                tm.tm_isdst = -1;
                let moment = libc::mktime(&mut tm);
                libc::localtime_r(&moment, &mut tm);
                if tm.tm_isdst == 0 {
                    break;
                }
            }
            out.write_unaligned(-tm.tm_gmtoff as i32);
        }
        0
    }
}

host_fn! {
    /// Windows' `tm` is nine 32-bit numbers, the start of macOS'.
    fn _mktime64(time: *mut [i32; 9]) -> i64 {
        if time.is_null() {
            return -1;
        }
        // SAFETY: the game's tm; an all-zero macOS tm is valid.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            std::ptr::copy_nonoverlapping(time.cast::<u8>(), (&raw mut tm).cast::<u8>(), 36);
            let moment = libc::mktime(&mut tm);
            if moment != -1 {
                std::ptr::copy_nonoverlapping((&raw const tm).cast::<u8>(), time.cast::<u8>(), 36);
            }
            moment
        }
    }
}

// ---------------------------------------------------------------- names

/// Writes a name as `GetComputerNameA` and `GetUserNameA` do. False: `*room` says what is needed.
///
/// # Safety
/// `room` is valid and `to` has `*room` bytes.
unsafe fn name_into(name: &CStr, to: *mut u8, room: *mut u32, counts_zero: bool) -> bool {
    let bytes = name.to_bytes_with_nul();
    // SAFETY: the caller's promise.
    unsafe {
        if to.is_null() || (room.read_unaligned() as usize) < bytes.len() {
            room.write_unaligned(bytes.len() as u32);
            return false;
        }
        to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        room.write_unaligned((bytes.len() - usize::from(!counts_zero)) as u32);
    }
    true
}

host_fn! {
    fn GetComputerNameA[ctx](to: *mut u8, room: *mut u32) -> i32 {
        // SAFETY: the game's buffer and its size; a host function's own registers.
        unsafe {
            let done = name_into(c"HALO-NATIVE", to, room, false);
            if !done {
                base(ctx, "SetLastError", &[111]);
            }
            done.into()
        }
    }
}
host_fn! {
    fn GetUserNameA[ctx](to: *mut u8, room: *mut u32) -> i32 {
        // SAFETY: as above.
        unsafe {
            let done = name_into(c"Player", to, room, true);
            if !done {
                base(ctx, "SetLastError", &[122]);
            }
            done.into()
        }
    }
}

// ---------------------------------------------------------------- files

/// A wide name as ordinary text with its zero. A null name stays null, for `hn-win32` to refuse.
struct Name(Option<Vec<u8>>);
impl Name {
    /// # Safety
    /// `text` is null or a wide string ended by a zero.
    unsafe fn new(text: *const u16) -> Self {
        Self((!text.is_null()).then(|| {
            // SAFETY: the caller's promise.
            let Ok(mut name) = String::from_utf16(unsafe { wide(text) }) else {
                loud_stop("a file name that is no Unicode text")
            };
            name.push('\0');
            name.into_bytes()
        }))
    }
    fn address(&self) -> u64 {
        self.0.as_ref().map_or(0, |n| n.as_ptr() as u64)
    }
}

/// A wide-character file function whose first argument is a name and whose others pass as they are.
macro_rules! wide_name {
    ($($name:ident => $plain:literal ($($arg:ident),*);)*) => {$(
        host_fn! {
            fn $name[ctx](path: *const u16 $(, $arg: u64)*) -> u32 {
                // SAFETY: the game's string; a host function's own registers.
                unsafe {
                    let path = Name::new(path);
                    base(ctx, $plain, &[path.address() $(, $arg)*]) as u32
                }
            }
        }
    )*};
}
wide_name! {
    CreateDirectoryW => "CreateDirectoryA" (security);
    DeleteFileW => "DeleteFileA" ();
    GetFileAttributesW => "GetFileAttributesA" ();
    GetFileAttributesExW => "GetFileAttributesExA" (level, out);
    RemoveDirectoryW => "RemoveDirectoryA" ();
    SetFileAttributesW => "SetFileAttributesA" (attributes);
}

host_fn! {
    fn MoveFileExW[ctx](from: *const u16, to: *const u16, flags: u32) -> u32 {
        // SAFETY: the game's strings; a host function's own registers.
        unsafe {
            let (from, to) = (Name::new(from), Name::new(to));
            base(ctx, "MoveFileExA", &[from.address(), to.address(), u64::from(flags)]) as u32
        }
    }
}

host_fn! {
    fn QueryDepthSList(header: *const u64) -> u16 {
        // SAFETY: the game's list head, as `hn-win32` keeps it: the depth is in the lowest 16 bits.
        unsafe { header.read() as u16 }
    }
}

// ---------------------------------------------------------------- network

thread_local! {
    static ADDRESS_TEXT: Cell<u64> = const { Cell::new(0) };
}
host_fn! {
    /// Address to text, in a buffer of this thread's. Nothing is looked up.
    fn inet_ntoa[ctx](address: u32) -> u64 {
        ADDRESS_TEXT.with(|kept| {
            if kept.get() == 0 {
                // SAFETY: a host function's own registers.
                kept.set(unsafe { base(ctx, "malloc", &[16]) });
            }
            let [a, b, c, d] = address.to_le_bytes();
            let text = format!("{a}.{b}.{c}.{d}\0");
            // SAFETY: 16 bytes of this thread's; the longest address with its zero is 16.
            unsafe { (kept.get() as *mut u8).copy_from_nonoverlapping(text.as_ptr(), text.len()) };
            kept.get()
        })
    }
}

host_fn! {
    /// How the engine's own runtime ends a thread that it started: the two calls in one.
    fn FreeLibraryAndExitThread[ctx](module: u64, code: u32) {
        // SAFETY: a host function's own registers; `ExitThread` does not come back.
        unsafe {
            base(ctx, "FreeLibrary", &[module]);
            base(ctx, "ExitThread", &[code.into()]);
        }
        loud_stop("ExitThread came back")
    }
}

// ---------------------------------------------------------------- the table

static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": CreateDirectoryW, DeleteFileW, FileTimeToSystemTime, GetComputerNameA, GetFileAttributesExW,
        GetFileAttributesW, FreeLibraryAndExitThread, MoveFileExW, QueryDepthSList, RemoveDirectoryW, SetFileAttributesW,
        SystemTimeToTzSpecificLocalTime;
    unfinished: DebugBreak, WriteFileEx
};
static ADVAPI32: &[HostFunction] = host_table! { "ADVAPI32.dll": GetUserNameA };
static RUNTIME: &[HostFunction] = host_table! {
    "api-ms-win-crt-convert-l1-1-0.dll": _i64toa_s, _i64tow_s, _itow_s, _strtoi64, _dupenv_s, _finite, roundf, exp,
        __stdio_common_vsnprintf_s, wcspbrk, wcsspn, _difftime64, _get_timezone, _mktime64
};
/// The file names these two by number only.
static SOCKETS: [HostFunction; 2] = [
    HostFunction {
        dll: "WS2_32.dll",
        name: "#12", // inet_ntoa
        call: inet_ntoa,
        finished: true,
    },
    HostFunction {
        dll: "WS2_32.dll",
        name: "#101", // WSAAsyncSelect
        call: WSAAsyncSelect,
        finished: false,
    },
];
host_fn! {
    /// It asks to be told about a socket, and there is none.
    fn WSAAsyncSelect() { loud_stop("WS2_32.dll!WSAAsyncSelect: there is no network") }
}
/// XAudio 2.9's third and fourth functions, by number. `hn-audio` has the others.
const fn audio(name: &'static str, call: GuestFn) -> HostFunction {
    HostFunction {
        dll: "XAudio2_9Redist.dll",
        name,
        call,
        finished: false,
    }
}
unsafe extern "C-unwind" fn audio_3(_: *mut GuestCtx) {
    loud_stop("unfinished function XAudio2_9Redist.dll!#3")
}
unsafe extern "C-unwind" fn audio_4(_: *mut GuestCtx) {
    loud_stop("unfinished function XAudio2_9Redist.dll!#4")
}
static AUDIO: [HostFunction; 2] = [audio("#3", audio_3), audio("#4", audio_4)];

/// All of them. `from_windows` is `hn_win32::all_functions()`.
pub fn table(from_windows: &[HostFunction]) -> Vec<HostFunction> {
    let found: Vec<HostFunction> = NEEDED
        .iter()
        .map(|&name| match from_windows.iter().find(|f| f.name == name) {
            Some(f) => *f,
            None => loud_stop(&format!("hn-reach: hn-win32 has no {name}")),
        })
        .collect();
    BASE.get_or_init(|| found);
    [KERNEL32, ADVAPI32, RUNTIME, &SOCKETS, &AUDIO].concat()
}

#[cfg(test)]
mod tests;
