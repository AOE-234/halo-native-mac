//! `KERNEL32`, `ADVAPI32`, `USER32` and `WS2_32`.
use super::{forward_cached, put, text, with_locals};
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

const KERNEL: &str = "KERNEL32.dll";
const USER_NAME: &[u8] = b"Player";
const COMPUTER_NAME: &[u8] = b"HALO-NATIVE";

/// Both name functions: the size goes in and out, with the zero counted only where Windows counts it.
///
/// # Safety
/// The game's buffer and size.
unsafe fn give_name(name: &[u8], to: u64, size: *mut u32, count_the_zero: bool) -> u32 {
    if size.is_null() {
        return 0;
    }
    let need = name.len() as u32 + 1;
    // SAFETY: the caller's promise.
    unsafe {
        if to == 0 || size.read_unaligned() < need {
            size.write_unaligned(need);
            return 0;
        }
        put(to, name);
        size.write_unaligned(need - u32::from(!count_the_zero));
    }
    1
}

host_fn! {
    fn GetUserNameA(to: u64, size: *mut u32) -> u32 {
        // SAFETY: the game's arguments.
        unsafe { give_name(USER_NAME, to, size, true) }
    }
}
host_fn! {
    fn GetComputerNameA(to: u64, size: *mut u32) -> u32 {
        // SAFETY: the game's arguments.
        unsafe { give_name(COMPUTER_NAME, to, size, false) }
    }
}
host_fn! { fn DebugBreak() { loud_stop("KERNEL32.dll!DebugBreak") } }

/// Year, month, weekday, day, hour, minute, second, milliseconds.
type SystemTime = [u16; 8];
/// 1 January 1601 to 1 January 1970, in seconds.
const EPOCH: i64 = 11_644_473_600;

fn system_time(seconds: i64, milliseconds: u16, local: bool) -> Option<SystemTime> {
    let seconds: libc::time_t = seconds;
    // SAFETY: a struct of numbers.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both are ours.
    let done = unsafe {
        if local {
            libc::localtime_r(&seconds, &mut tm)
        } else {
            libc::gmtime_r(&seconds, &mut tm)
        }
    };
    (!done.is_null()).then(|| {
        [
            (tm.tm_year + 1900) as u16,
            tm.tm_mon as u16 + 1,
            tm.tm_wday as u16,
            tm.tm_mday as u16,
            tm.tm_hour as u16,
            tm.tm_min as u16,
            tm.tm_sec as u16,
            milliseconds,
        ]
    })
}

/// A file time (tenths of microseconds since 1601) as a date in UTC.
fn date_of(file_time: u64) -> Option<SystemTime> {
    if file_time >= 1 << 63 {
        return None;
    }
    let seconds = (file_time / 10_000_000) as i64 - EPOCH;
    system_time(seconds, (file_time / 10_000 % 1000) as u16, false)
}

host_fn! {
    fn FileTimeToSystemTime(time: *const u64, out: *mut SystemTime) -> u32 {
        if time.is_null() || out.is_null() {
            return 0;
        }
        // SAFETY: the game's two pointers.
        unsafe {
            match date_of(time.read_unaligned()) {
                Some(date) => out.write_unaligned(date),
                None => return 0,
            }
        }
        1
    }
}
host_fn! {
    /// Only for this Mac's own zone.
    fn SystemTimeToTzSpecificLocalTime(zone: u64, utc: *const SystemTime, out: *mut SystemTime) -> u32 {
        if zone != 0 {
            loud_stop("KERNEL32.dll!SystemTimeToTzSpecificLocalTime: another time zone");
        }
        if utc.is_null() || out.is_null() {
            return 0;
        }
        // SAFETY: the game's struct.
        let [year, month, _, day, hour, minute, second, milliseconds] = unsafe { utc.read_unaligned() };
        // SAFETY: a struct of numbers.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = i32::from(year) - 1900;
        tm.tm_mon = i32::from(month) - 1;
        tm.tm_mday = day.into();
        tm.tm_hour = hour.into();
        tm.tm_min = minute.into();
        tm.tm_sec = second.into();
        // SAFETY: a full struct.
        let seconds = unsafe { libc::timegm(&mut tm) };
        let Some(local) = system_time(seconds, milliseconds, true) else { return 0 };
        // SAFETY: the game's pointer.
        unsafe { out.write_unaligned(local) };
        1
    }
}

host_fn! {
    fn GetFileSize[ctx](file: u64, high: *mut u32) -> u32 {
        // SAFETY: a number on the game stack for `GetFileSizeEx` to fill.
        unsafe {
            with_locals(ctx, 32, |at| {
                if forward_cached!(ctx, KERNEL, "GetFileSizeEx", &[file, at]) as u32 == 0 {
                    return u32::MAX;
                }
                let size = (at as *const u64).read();
                if !high.is_null() {
                    high.write_unaligned((size >> 32) as u32);
                }
                size as u32
            })
        }
    }
}

/// The full form of a Windows path, without `.` and `..`, from a current folder that is already full.
pub(crate) fn full_path(current: &str, name: &str) -> String {
    let name = name.replace('/', "\\");
    let bytes = name.as_bytes();
    let whole = if bytes.len() >= 2 && bytes[1] == b':' {
        name.clone()
    } else if name.starts_with('\\') {
        format!("{}{name}", current.get(..2).unwrap_or("C:"))
    } else {
        format!("{}\\{name}", current.trim_end_matches('\\'))
    };
    let (drive, rest) = whole.split_at(2);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let mut full = format!("{drive}\\{}", parts.join("\\"));
    if name.ends_with('\\') && !full.ends_with('\\') {
        full.push('\\');
    }
    full
}

host_fn! {
    fn GetFullPathNameA[ctx](name: u64, room: u32, to: u64, file_part: *mut u64) -> u32 {
        if name == 0 {
            return 0;
        }
        // SAFETY: the game's string, and room on the game stack for the current folder.
        let (name, current) = unsafe {
            let current = with_locals(ctx, 1040, |at| {
                forward_cached!(ctx, KERNEL, "GetCurrentDirectoryA", &[1024, at]);
                text::<u8>(at)
            });
            (text::<u8>(name), current)
        };
        let full = full_path(&String::from_utf8_lossy(&current), &String::from_utf8_lossy(&name));
        let need = full.len() as u32 + 1;
        if to == 0 || room < need {
            return need;
        }
        // SAFETY: it fits.
        unsafe {
            put(to, full.as_bytes());
            if !file_part.is_null() {
                let last = full.rfind('\\').map_or(0, |n| n + 1);
                file_part.write_unaligned(if last == full.len() { 0 } else { to + last as u64 });
            }
        }
        need - 1
    }
}

host_fn! {
    fn GetModuleHandleExA[ctx](flags: u32, name: u64, out: u64) -> u32 {
        /// `name` is an address inside the module, not a name.
        const FROM_ADDRESS: u32 = 4;
        // SAFETY: the game's arguments; a name is widened on the game stack.
        unsafe {
            if name == 0 || flags & FROM_ADDRESS != 0 {
                return forward_cached!(ctx, KERNEL, "GetModuleHandleExW", &[flags.into(), name, out]) as u32;
            }
            let wide: Vec<u16> = String::from_utf8_lossy(&text::<u8>(name)).encode_utf16().collect();
            if wide.len() >= 520 {
                return 0;
            }
            with_locals(ctx, 1056, |at| {
                put(at, &wide);
                forward_cached!(ctx, KERNEL, "GetModuleHandleExW", &[flags.into(), at, out]) as u32
            })
        }
    }
}

host_fn! {
    /// Windows 10, 22H2, as today's app says it is.
    fn GetVersionExA(info: u64) -> u32 {
        if info == 0 {
            return 0;
        }
        // SAFETY: the game's struct, whose first number is its size: 148 bytes, or 156 with the longer end.
        unsafe {
            let size = (info as *const u32).read_unaligned();
            if size != 148 && size != 156 {
                return 0;
            }
            ((info + 4) as *mut u8).write_bytes(0, size as usize - 4);
            ((info + 4) as *mut [u32; 4]).write_unaligned([10, 0, 19045, 2]);
            if size == 156 {
                ((info + 154) as *mut u8).write(1); // a workstation
            }
        }
        1
    }
}

host_fn! {
    /// The count in the first word of the list's head, where `hn-win32`'s list functions keep it.
    fn QueryDepthSList(head: *const u64) -> u16 {
        if head.is_null() {
            return 0;
        }
        // SAFETY: the game's list head.
        unsafe { head.read_unaligned() as u16 }
    }
}
host_fn! {
    /// macOS places threads itself. Answers with the mask of all processors, the one in force.
    fn SetThreadAffinityMask(_thread: u64, mask: u64) -> u64 {
        if mask == 0 {
            return 0;
        }
        let processors = std::thread::available_parallelism().map_or(1, |n| n.get()).min(64);
        u64::MAX >> (64 - processors)
    }
}

// --- the window, of which there is one and which the engine does not own ---

static LONGS: Mutex<BTreeMap<(u64, i32), u64>> = Mutex::new(BTreeMap::new());

host_fn! {
    fn GetWindowLongPtrW(window: u64, index: i32) -> u64 {
        let longs = LONGS.lock().unwrap_or_else(PoisonError::into_inner);
        longs.get(&(window, index)).copied().unwrap_or(0)
    }
}
host_fn! {
    /// Keeps the value for the engine to read back. Nothing calls a window procedure.
    fn SetWindowLongPtrW(window: u64, index: i32, value: u64) -> u64 {
        let mut longs = LONGS.lock().unwrap_or_else(PoisonError::into_inner);
        longs.insert((window, index), value).unwrap_or(0)
    }
}
host_fn! { fn CallWindowProcW() { loud_stop("USER32.dll!CallWindowProcW") } }
host_fn! { fn GetGUIThreadInfo() { loud_stop("USER32.dll!GetGUIThreadInfo") } }
host_fn! {
    /// The window fills the screen from its corner.
    fn ClientToScreen(_window: u64, point: u64) -> u32 { (point != 0).into() }
}
host_fn! {
    /// The window has no parent and no owner.
    fn GetAncestor(window: u64, _which: u32) -> u64 { window }
}
host_fn! { fn IsIconic(_window: u64) -> u32 { 0 } }
host_fn! {
    fn GetSystemMetrics(index: i32) -> i32 {
        unsafe extern "C-unwind" {
            fn hn_w32_system_metric(index: i32) -> i32;
        }
        // SAFETY: `hn-win32`'s, which stops for what it does not know.
        unsafe { hn_w32_system_metric(index) }
    }
}
/// What [`RegisterDeviceNotificationW`] hands out.
const NOTIFICATION: u64 = 0x1_0020;
host_fn! {
    /// Controllers come to the game through XInput and DirectInput, so this never sends a message.
    fn RegisterDeviceNotificationW(recipient: u64, filter: u64, _flags: u32) -> u64 {
        if recipient == 0 || filter == 0 { 0 } else { NOTIFICATION }
    }
}
host_fn! {
    fn UnregisterDeviceNotification(handle: u64) -> u32 { (handle == NOTIFICATION).into() }
}

host_fn! { fn WSAAsyncSelect() { loud_stop("WS2_32.dll!WSAAsyncSelect: there is no network") } }
host_fn! { fn inet_ntoa() { loud_stop("WS2_32.dll!inet_ntoa: there is no network") } }

pub static ADVAPI32: &[HostFunction] = host_table! { "ADVAPI32.dll": GetUserNameA };
pub static KERNEL32: &[HostFunction] = host_table! {
    "KERNEL32.dll": DebugBreak, FileTimeToSystemTime, GetComputerNameA, GetFileSize, GetFullPathNameA,
    GetModuleHandleExA, GetVersionExA, QueryDepthSList, SetThreadAffinityMask,
    SystemTimeToTzSpecificLocalTime
};
pub static USER32: &[HostFunction] = host_table! {
    "USER32.dll": CallWindowProcW, ClientToScreen, GetAncestor, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowLongPtrW, IsIconic, RegisterDeviceNotificationW, SetWindowLongPtrW, UnregisterDeviceNotification
};
const fn by_number(name: &'static str, call: hn_abi::GuestFn) -> HostFunction {
    HostFunction {
        dll: "WS2_32.dll",
        name,
        call,
        finished: false,
    }
}
/// The engine imports both by number, 101 and 12, which `hn-win32` does not turn into names.
pub static WS2_32: &[HostFunction] = &[
    by_number("#101", WSAAsyncSelect),
    by_number("#12", inet_ntoa),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shims::test_game::Game;

    #[test]
    fn paths() {
        assert_eq!(full_path("C:\\Halo", "maps/../a.map"), "C:\\Halo\\a.map");
        assert_eq!(full_path("C:\\Halo\\", ".\\x\\"), "C:\\Halo\\x\\");
        assert_eq!(full_path("C:\\Halo", "\\x"), "C:\\x");
        assert_eq!(full_path("C:\\Halo", "D:\\y\\..\\..\\z"), "D:\\z");
    }

    #[test]
    fn dates_and_names() {
        // 24 December 2026, 20:38:00 UTC.
        let time = (1_798_144_680 + EPOCH) as u64 * 10_000_000 + 5_000;
        assert_eq!(date_of(time), Some([2026, 12, 4, 24, 20, 38, 0, 0]));
        let mut game = Game::new();
        let mut name = [0xffu8; 32];
        let mut size = 3u32;
        let args = [name.as_mut_ptr() as u64, &raw mut size as u64];
        assert_eq!(game.call(GetComputerNameA, &args), 0);
        assert_eq!(size, 12);
        assert_eq!(game.call(GetComputerNameA, &args), 1);
        assert_eq!((size, &name[..12]), (11, &b"HALO-NATIVE\0"[..]));
    }
}
