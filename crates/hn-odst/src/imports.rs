//! The Windows functions `halo3odst.dll` imports that `halo3.dll` and its files do not, and that `hn-win32` does not
//! have: twelve of them. (`?_Xout_of_range` is there already, and the four new Bink functions come from the converted
//! `bink2w64.dll`.) Nothing here opens a connection.
//!
//! The program hands [`table`] to `hn_win32::provide`.
use hn_abi::{GuestCtx, GuestFn, HostFunction, call_guest, host_fn, host_table, loud_stop};
use std::ffi::{CStr, c_char};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

/// `SetLastError` of `hn-win32`.
static SET_LAST_ERROR: OnceLock<GuestFn> = OnceLock::new();
const NO_MORE_ITEMS: u32 = 259;
/// The one "list of devices". It holds none, so nothing is ever read from it.
const NO_DEVICES: u64 = 0x0DE7_1CE5;

/// # Safety
/// `ctx` belongs to this thread and has a game stack with room.
unsafe fn set_last_error(ctx: *mut GuestCtx, error: u32) {
    let Some(&function) = SET_LAST_ERROR.get() else {
        loud_stop("hn-odst: no SetLastError was handed in")
    };
    // SAFETY: the caller's promise; SetLastError takes one number.
    unsafe { call_guest(ctx, function, &[error.into()]) };
}

host_fn! {
    fn towupper(c: u16) -> u16 {
        // The C locale, which the engine never changes: only a to z.
        if (u16::from(b'a')..=u16::from(b'z')).contains(&c) { c - 32 } else { c }
    }
}
host_fn! {
    fn _wcsupr(text: *mut u16) -> *mut u16 {
        if text.is_null() {
            loud_stop("_wcsupr(null)");
        }
        let mut at = text;
        // SAFETY: the game's string, ended by a zero.
        unsafe {
            while at.read() != 0 {
                let c = at.read();
                if (u16::from(b'a')..=u16::from(b'z')).contains(&c) {
                    at.write(c - 32);
                }
                at = at.add(1);
            }
        }
        text
    }
}
host_fn! {
    fn wcsncpy(to: *mut u16, from: *const u16, count: usize) -> *mut u16 {
        let mut ended = false;
        for i in 0..count {
            // SAFETY: the game's buffers: `to` has `count` places, `from` is read only up to its zero.
            unsafe {
                let c = if ended { 0 } else { from.add(i).read() };
                ended = c == 0;
                to.add(i).write(c);
            }
        }
        to
    }
}

// `Concurrency::critical_section`: the engine makes and ends some, and imports nothing that locks one.
host_fn! { fn critical_section_new(this: u64) -> u64 { this } }
host_fn! { fn critical_section_end(_this: u64) {} }

// SetupAPI: this program has no Windows devices, so every list of them is empty.
host_fn! { fn SetupDiGetClassDevsA() -> u64 { NO_DEVICES } }
host_fn! { fn SetupDiDestroyDeviceInfoList(_list: u64) -> i32 { 1 } }
host_fn! {
    fn SetupDiEnumDeviceInterfaces[ctx]() -> i32 {
        // SAFETY: a host function's own registers.
        unsafe { set_last_error(ctx, NO_MORE_ITEMS) };
        0
    }
}

host_fn! {
    /// The engine asks for the screen's width and height, and draws no larger than that.
    fn GetSystemMetrics(index: i32) -> i32 {
        unsafe extern "C-unwind" {
            fn hn_w32_system_metric(index: i32) -> i32;
        }
        // SAFETY: `hn-win32`'s, which stops for what it does not know.
        unsafe { hn_w32_system_metric(index) }
    }
}

host_fn! {
    /// Text to address. Only reads the text.
    fn inet_pton(family: i32, text: *const c_char, out: *mut u8) -> i32 {
        if text.is_null() || out.is_null() {
            loud_stop("inet_pton(null)");
        }
        // SAFETY: the game's string.
        let text = unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("");
        let bytes: Option<Vec<u8>> = match family {
            2 => text.parse::<Ipv4Addr>().ok().map(|a| a.octets().into()),
            23 => text.parse::<Ipv6Addr>().ok().map(|a| a.octets().into()),
            _ => loud_stop("inet_pton with an unknown family"),
        };
        match bytes {
            // SAFETY: the game's buffer has room for the family's address.
            Some(bytes) => unsafe {
                out.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                1
            },
            None => 0,
        }
    }
}

static STRINGS: &[HostFunction] = host_table! {
    "api-ms-win-crt-string-l1-1-0.dll": towupper, _wcsupr, wcsncpy
};
static SETUP: &[HostFunction] = host_table! {
    "SETUPAPI.dll": SetupDiGetClassDevsA, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces;
    // Only reached for a device of a list, and no list has one.
    unfinished: SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceInterfaceDetailW
};
static USER: &[HostFunction] = host_table! { "USER32.dll": GetSystemMetrics };
static SOCKETS: &[HostFunction] = host_table! { "WS2_32.dll": inet_pton };

const fn named(dll: &'static str, name: &'static str, call: GuestFn) -> HostFunction {
    HostFunction {
        dll,
        name,
        call,
        finished: true,
    }
}
static CONCRT: [HostFunction; 2] = [
    named(
        "CONCRT140.dll",
        "??0critical_section@Concurrency@@QEAA@XZ",
        critical_section_new,
    ),
    named(
        "CONCRT140.dll",
        "??1critical_section@Concurrency@@QEAA@XZ",
        critical_section_end,
    ),
];

/// All of them. `base` is `hn_win32::all_functions()`, for the one function that is needed from there.
pub fn table(base: &[HostFunction]) -> Vec<HostFunction> {
    let Some(set) = base.iter().find(|f| f.name == "SetLastError") else {
        loud_stop("hn-odst: hn-win32 has no SetLastError")
    };
    SET_LAST_ERROR.get_or_init(|| set.call);
    [STRINGS, SETUP, USER, SOCKETS, &CONCRT].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for `hn-win32`'s, which is not linked into these tests.
    #[unsafe(no_mangle)]
    extern "C-unwind" fn hn_w32_system_metric(index: i32) -> i32 {
        index
    }
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

    static ERROR: AtomicU32 = AtomicU32::new(0);
    host_fn! { fn fake_set_last_error(error: u32) { ERROR.store(error, SeqCst) } }

    fn call(name: &str, args: &[u64]) -> u64 {
        let base = [named("KERNEL32.dll", "SetLastError", fake_set_last_error)];
        let function = table(&base).into_iter().find(|f| f.name == name).unwrap();
        let mut stack = vec![0u128; 64];
        let mut ctx = GuestCtx::new();
        ctx.rsp = stack.as_mut_ptr() as u64 + 16 * 48;
        // SAFETY: valid registers and stack, and arguments as the function takes them.
        unsafe { call_guest(&mut ctx, function.call, args) }
    }

    #[test]
    fn wide_strings() {
        let mut text: Vec<u16> = "aZ9é\0".encode_utf16().collect();
        call("_wcsupr", &[text.as_mut_ptr() as u64]);
        assert_eq!(String::from_utf16(&text).unwrap(), "AZ9é\0");
        let mut to = [7u16; 7];
        call(
            "wcsncpy",
            &[to.as_mut_ptr() as u64, text.as_ptr() as u64, 6],
        );
        assert_eq!(to, [65, 90, 57, 233, 0, 0, 7]);
    }

    #[test]
    fn there_are_no_devices() {
        assert_eq!(
            call("SetupDiEnumDeviceInterfaces", &[NO_DEVICES, 0, 0, 0, 0]) as u32,
            0
        );
        assert_eq!(ERROR.load(SeqCst), NO_MORE_ITEMS);
    }

    #[test]
    fn addresses_are_only_read() {
        let mut out = [0u8; 16];
        let out_at = out.as_mut_ptr() as u64;
        assert_eq!(
            call("inet_pton", &[2, c"10.0.0.7".as_ptr() as u64, out_at]),
            1
        );
        assert_eq!(out[..4], [10, 0, 0, 7]);
        assert_eq!(call("inet_pton", &[2, c"halo".as_ptr() as u64, out_at]), 0);
    }

    #[test]
    fn twelve_functions_each_once() {
        let base = [named("KERNEL32.dll", "SetLastError", fake_set_last_error)];
        let names: std::collections::BTreeSet<_> = table(&base).iter().map(|f| f.name).collect();
        assert_eq!(names.len(), 12);
    }
}
