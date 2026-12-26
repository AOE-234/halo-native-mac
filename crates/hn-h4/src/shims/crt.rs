//! The C runtime's part.
use super::{forward_cached, put, text};
use hn_abi::{HostFunction, host_fn, host_table};

const EINVAL: i32 = 22;
const ERANGE: i32 = 34;
const TRUNCATE: u64 = u64::MAX;

fn digits(mut value: u64, radix: u64, negative: bool) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(value % radix) as usize]);
        value /= radix;
        if value == 0 {
            break;
        }
    }
    if negative {
        out.push(b'-');
    }
    out.reverse();
    out
}

/// The `_s` conversions: only radix 10 has a sign, and a buffer too small is left empty.
fn number<T: Copy + Default + From<u8>>(
    value: i64,
    bits: u32,
    to: u64,
    room: u64,
    radix: i32,
) -> i32 {
    if to == 0 || room == 0 {
        return EINVAL;
    }
    // SAFETY: the game's buffer of `room` characters.
    unsafe { put::<T>(to, &[]) };
    if !(2..=36).contains(&radix) {
        return EINVAL;
    }
    let negative = radix == 10 && value < 0;
    let magnitude = if negative {
        value.unsigned_abs()
    } else {
        value as u64 & (u64::MAX >> (64 - bits))
    };
    let out: Vec<T> = digits(magnitude, radix as u64, negative)
        .into_iter()
        .map(T::from)
        .collect();
    if out.len() as u64 >= room {
        return ERANGE;
    }
    // SAFETY: it fits.
    unsafe { put(to, &out) };
    0
}

host_fn! {
    fn _i64toa_s(value: i64, to: u64, room: u64, radix: i32) -> i32 {
        number::<u8>(value, 64, to, room, radix)
    }
}
host_fn! {
    fn _i64tow_s(value: i64, to: u64, room: u64, radix: i32) -> i32 {
        number::<u16>(value, 64, to, room, radix)
    }
}
host_fn! {
    fn _itow_s(value: i32, to: u64, room: u64, radix: i32) -> i32 {
        number::<u16>(value.into(), 32, to, room, radix)
    }
}
host_fn! {
    /// The game has no environment variables of its own.
    fn _dupenv_s(value: *mut u64, length: *mut u64, name: u64) -> i32 {
        if value.is_null() || name == 0 {
            return EINVAL;
        }
        // SAFETY: the game's two pointers.
        unsafe {
            value.write_unaligned(0);
            if !length.is_null() {
                length.write_unaligned(0);
            }
        }
        0
    }
}

host_fn! { fn _finite(x: f64) -> i32 { x.is_finite().into() } }
host_fn! { fn atan(x: f64) -> f64 { x.atan() } }
host_fn! { fn cos(x: f64) -> f64 { x.cos() } }
host_fn! { fn exp(x: f64) -> f64 { x.exp() } }
host_fn! { fn log10(x: f64) -> f64 { x.log10() } }
host_fn! { fn tan(x: f64) -> f64 { x.tan() } }

host_fn! {
    /// `_snprintf_s`, by way of the plain `sprintf` that `hn-win32` has.
    fn __stdio_common_vsnprintf_s[ctx](options: u64, to: u64, room: u64, most: u64, format: u64, locale: u64, list: u64) -> i32 {
        const LIBRARY: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
        /// `_CRT_INTERNAL_PRINTF_STANDARD_SNPRINTF_BEHAVIOR`: give the length that was needed.
        const STANDARD: u64 = 2;
        if to == 0 || room == 0 || format == 0 {
            return -1;
        }
        let args = [options | STANDARD, 0, 0, format, locale, list];
        // SAFETY: the game's format and list.
        let need = unsafe { forward_cached!(ctx, LIBRARY, "__stdio_common_vsprintf", &args) } as i32;
        let Ok(need) = u64::try_from(need) else { return -1 };
        let limit = if most == TRUNCATE { room - 1 } else { most.min(room - 1) };
        if need > limit && most != TRUNCATE && most >= room {
            // SAFETY: the game's buffer.
            unsafe { put::<u8>(to, &[]) };
            return -1;
        }
        let args = [options | STANDARD, to, need.min(limit) + 1, format, locale, list];
        // SAFETY: the buffer has room for what is asked.
        unsafe { forward_cached!(ctx, LIBRARY, "__stdio_common_vsprintf", &args) };
        // SAFETY: inside the buffer.
        unsafe { ((to + need.min(limit)) as *mut u8).write(0) };
        if need > limit { -1 } else { need as i32 }
    }
}

/// Appends at most `count` characters of `from`.
///
/// # Safety
/// The game's buffer of `room` characters and its string.
unsafe fn append<T: Copy + Default + PartialEq>(to: u64, room: u64, from: u64, count: u64) -> i32 {
    if to == 0 || room == 0 {
        return EINVAL;
    }
    // SAFETY: the caller's promise, here and below.
    unsafe {
        let had =
            (0..room).find(|&n| (to as *const T).add(n as usize).read_unaligned() == T::default());
        let (Some(had), true) = (had, from != 0 || count == 0) else {
            put::<T>(to, &[]);
            return EINVAL;
        };
        let mut more = Vec::new();
        while (more.len() as u64) < count {
            let next = (from as *const T).add(more.len()).read_unaligned();
            if next == T::default() {
                break;
            }
            more.push(next);
        }
        let mut result = 0;
        if had + more.len() as u64 >= room {
            if count != TRUNCATE {
                put::<T>(to, &[]);
                return ERANGE;
            }
            more.truncate((room - had - 1) as usize);
            result = 80; // STRUNCATE
        }
        put(to + had * size_of::<T>() as u64, &more);
        result
    }
}

host_fn! {
    fn strcat_s(to: u64, room: u64, from: u64) -> i32 {
        if from == 0 {
            // SAFETY: the game's buffer.
            unsafe { if to != 0 && room != 0 { put::<u8>(to, &[]) } };
            return EINVAL;
        }
        // Without a limit of its own, but never one that means "cut to fit".
        // SAFETY: the game's strings.
        unsafe { append::<u8>(to, room, from, TRUNCATE - 1) }
    }
}
host_fn! {
    fn wcsncat_s(to: u64, room: u64, from: u64, count: u64) -> i32 {
        // SAFETY: the game's strings.
        unsafe { append::<u16>(to, room, from, count) }
    }
}
host_fn! {
    fn strnlen(at: u64, most: u64) -> u64 {
        // SAFETY: the game's string, read up to its zero or `most`.
        (0..most).find(|&n| unsafe { ((at + n) as *const u8).read() } == 0).unwrap_or(most)
    }
}
host_fn! {
    fn wcsrchr(at: u64, wanted: u16) -> u64 {
        // SAFETY: the game's string.
        let all = unsafe { text::<u16>(at) };
        let place = if wanted == 0 { Some(all.len()) } else { all.iter().rposition(|&c| c == wanted) };
        place.map_or(0, |n| at + 2 * n as u64)
    }
}

/// Windows' `struct tm`: nine numbers in the order of the Mac's first nine.
type WindowsTime = [i32; 9];

fn mac_time(t: WindowsTime) -> libc::tm {
    // SAFETY: a struct of numbers and a pointer, all of which may be 0.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    [
        tm.tm_sec,
        tm.tm_min,
        tm.tm_hour,
        tm.tm_mday,
        tm.tm_mon,
        tm.tm_year,
        tm.tm_wday,
        tm.tm_yday,
        tm.tm_isdst,
    ] = t;
    tm
}
fn windows_time(tm: &libc::tm) -> WindowsTime {
    [
        tm.tm_sec,
        tm.tm_min,
        tm.tm_hour,
        tm.tm_mday,
        tm.tm_mon,
        tm.tm_year,
        tm.tm_wday,
        tm.tm_yday,
        tm.tm_isdst,
    ]
}

host_fn! {
    fn _mktime64(at: *mut WindowsTime) -> i64 {
        if at.is_null() {
            return -1;
        }
        // SAFETY: the game's struct.
        let mut tm = mac_time(unsafe { at.read_unaligned() });
        // SAFETY: a full struct.
        let seconds = unsafe { libc::mktime(&mut tm) };
        if seconds < 0 {
            return -1;
        }
        // SAFETY: as above.
        unsafe { at.write_unaligned(windows_time(&tm)) };
        seconds
    }
}
host_fn! {
    fn _difftime64(end: i64, begin: i64) -> f64 { (end - begin) as f64 }
}
host_fn! {
    /// Seconds west of Greenwich, without summer time.
    fn _get_timezone(out: *mut i32) -> i32 {
        if out.is_null() {
            return EINVAL;
        }
        // SAFETY: asks for the zone at one time.
        let (now, mut tm) = unsafe { (libc::time(std::ptr::null_mut()), std::mem::zeroed::<libc::tm>()) };
        // SAFETY: both are ours.
        unsafe { libc::localtime_r(&now, &mut tm) };
        let summer = if tm.tm_isdst > 0 { 3600 } else { 0 };
        // SAFETY: the game's pointer.
        unsafe { out.write_unaligned((summer - tm.tm_gmtoff) as i32) };
        0
    }
}
host_fn! {
    /// `"Thu Dec 24 20:38:00 2026\n"`, 26 bytes with the zero.
    fn _ctime64_s(to: u64, room: u64, time: *const i64) -> i32 {
        if to == 0 || room == 0 {
            return EINVAL;
        }
        // SAFETY: the game's buffer.
        unsafe { put::<u8>(to, &[]) };
        if room < 26 || time.is_null() {
            return EINVAL;
        }
        // SAFETY: the game's number.
        let seconds: libc::time_t = unsafe { time.read_unaligned() };
        // SAFETY: a struct of numbers.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both are ours.
        if !(0..=32_535_215_999).contains(&seconds) || unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
            return EINVAL;
        }
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let line = format!(
            "{} {} {:02} {:02}:{:02}:{:02} {}\n",
            DAYS[tm.tm_wday as usize % 7],
            MONTHS[tm.tm_mon as usize % 12],
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
            tm.tm_year + 1900,
        );
        // SAFETY: at most 25 characters and a zero.
        unsafe { put(to, &line.as_bytes()[..line.len().min(25)]) };
        0
    }
}

pub static CONVERT: &[HostFunction] =
    host_table! { "api-ms-win-crt-convert-l1-1-0.dll": _i64toa_s, _i64tow_s, _itow_s };
pub static ENVIRONMENT: &[HostFunction] =
    host_table! { "api-ms-win-crt-environment-l1-1-0.dll": _dupenv_s };
pub static MATH: &[HostFunction] =
    host_table! { "api-ms-win-crt-math-l1-1-0.dll": _finite, atan, cos, exp, log10, tan };
pub static STDIO: &[HostFunction] =
    host_table! { "api-ms-win-crt-stdio-l1-1-0.dll": __stdio_common_vsnprintf_s };
pub static STRING: &[HostFunction] =
    host_table! { "api-ms-win-crt-string-l1-1-0.dll": strcat_s, strnlen, wcsncat_s };
pub static TIME: &[HostFunction] = host_table! {
    "api-ms-win-crt-time-l1-1-0.dll": _ctime64_s, _difftime64, _get_timezone, _mktime64
};
pub static VCRUNTIME: &[HostFunction] = host_table! { "VCRUNTIME140.dll": wcsrchr };
