//! Install after shared services and before loading images. Preserve the
//! loader's native exports and the Windows sandbox. Missing APIs stop by
//! full DLL and symbol. D3DX and ATI are supplied only by the scoped host.
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, Win32Host, call_guest, host_fn, host_table, loud_stop,
};
use hn_win32::Windows;
use std::io::Write as _;
use std::{
    ffi::{CStr, CString},
    sync::OnceLock,
};
macro_rules! stop {
    ($d:literal,$n:literal) => {
        HostFunction {
            dll: $d,
            name: $n,
            finished: false,
            call: {
                unsafe extern "C-unwind" fn stop(_: *mut hn_abi::GuestCtx) {
                    hn_abi::loud_stop(concat!("Halo 2: ", $d, "!", $n))
                }
                stop
            },
        }
    };
}
#[path = "names.rs"]
mod names;
pub use names::EXPORTS;
fn finished(dll: &str, name: &str) -> GuestFn {
    Windows
        .function(dll, name)
        .filter(|f| f.finished)
        .unwrap_or_else(|| loud_stop(&format!("{dll}!{name}")))
        .call
}
/// For a name that is only known while running. It is looked up in the whole table each time.
#[cfg(test)]
pub(crate) fn named(ctx: *mut GuestCtx, dll: &str, name: &str, args: &[u64]) -> u64 {
    // SAFETY: the host function owns the game turn and register block.
    unsafe { call_guest(ctx, finished(dll, name), args) }
}
/// One written call of a Windows function. The table cannot change once an image is loaded, so the place
/// keeps the function it found the first time.
pub(crate) fn at(
    place: &OnceLock<GuestFn>,
    ctx: *mut GuestCtx,
    dll: &str,
    name: &str,
    args: &[u64],
) -> u64 {
    let f = *place.get_or_init(|| finished(dll, name));
    // SAFETY: the host function owns the game turn and register block.
    unsafe { call_guest(ctx, f, args) }
}
// Only fixed names: a place with a changing name would keep the first one.
macro_rules! call {
    ($ctx:expr, $dll:literal, $name:literal, $args:expr $(,)?) => {{
        static PLACE: std::sync::OnceLock<hn_abi::GuestFn> = std::sync::OnceLock::new();
        $crate::imports::at(&PLACE, $ctx, $dll, $name, $args)
    }};
}
macro_rules! k {
    ($ctx:expr, $name:literal, $args:expr $(,)?) => {
        $crate::imports::call!($ctx, "kernel32.dll", $name, $args)
    };
}
pub(crate) use {call, k};
pub(crate) fn wide(p: *const u16) -> Vec<u16> {
    if p.is_null() {
        loud_stop("null UTF-16 input")
    }
    let mut buf = Vec::new();
    for i in 0..32768 {
        let c = unsafe { p.add(i).read_unaligned() };
        if c == 0 {
            return buf;
        }
        buf.push(c);
    }
    loud_stop("unterminated UTF-16 input")
}
fn narrow(p: *const u16) -> CString {
    let text = String::from_utf16(&wide(p)).unwrap_or_else(|_| loud_stop("invalid UTF-16 path"));
    CString::new(text).unwrap_or_else(|_| loud_stop("embedded null"))
}
macro_rules! path {
    ($w:ident,$a:literal) => {
        host_fn! {fn $w[ctx](p:*const u16,b:u64,c:u64)->u32{
            let text=narrow(p);k!(ctx,$a,&[text.as_ptr() as u64,b,c])as u32
        }}
    };
}
path!(GetFileAttributesW, "GetFileAttributesA");
path!(GetFileAttributesExW, "GetFileAttributesExA");
path!(SetFileAttributesW, "SetFileAttributesA");
path!(DeleteFileW, "DeleteFileA");
path!(CreateDirectoryW, "CreateDirectoryA");
path!(RemoveDirectoryW, "RemoveDirectoryA");
host_fn! {
    fn MoveFileW[ctx](src: *const u16, dst: *const u16) -> u32 {
        let (src, dst) = (narrow(src), narrow(dst));
        k!(
            ctx,
            "MoveFileA",
            &[src.as_ptr() as u64, dst.as_ptr() as u64],
        ) as u32
    }
}
host_fn! {
    fn GetCurrentDirectoryW[ctx](cap: usize, out: *mut u16) -> u32 {
        let mut b = [0u8; 32768];
        let n = k!(ctx, "GetCurrentDirectoryA", &[32768, b.as_mut_ptr() as u64]) as usize;
        if n == 0 || n >= b.len() {
            return 0;
        }
        let units: Vec<_> = String::from_utf8_lossy(&b[..n])
            .encode_utf16()
            .chain([0])
            .collect();
        if cap < units.len() || out.is_null() {
            return units.len() as u32;
        }
        unsafe { out.copy_from_nonoverlapping(units.as_ptr(), units.len()) };
        units.len() as u32 - 1
    }
}
host_fn! {
    fn GetCommandLineW[ctx]() -> u64 {
        static LINE: OnceLock<u64> = OnceLock::new();
        *LINE.get_or_init(|| {
            let p = k!(ctx, "GetCommandLineA", &[]) as *const i8;
            if p.is_null() {
                loud_stop("GetCommandLineA returned null")
            }
            let s = unsafe { CStr::from_ptr(p) }
                .to_string_lossy()
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>();
            let mem = Windows
                .allocate(
                    None,
                    (s.len() * 2) as u64,
                    hn_abi::memory::Protection::ReadWrite,
                )
                .unwrap_or_else(|e| loud_stop(&e.0));
            unsafe { (mem.address as *mut u16).copy_from_nonoverlapping(s.as_ptr(), s.len()) };
            mem.address
        })
    }
}
host_fn! {
    fn LoadLibraryExW[ctx](p: u64, file: u64, flags: u32) -> u64 {
        if file != 0 || flags & !(0x1f00 | 8) != 0 {
            loud_stop("LoadLibraryExW flags")
        }
        k!(ctx, "LoadLibraryW", &[p])
    }
}
host_fn! {
    fn CreateSemaphoreExW[ctx](a: u64, b: u64, c: u64, d: u64, f: u32, _access: u32) -> u64 {
        if f != 0 {
            return 0;
        }
        k!(ctx, "CreateSemaphoreW", &[a, b, c, d])
    }
}
host_fn! {
    fn InitializeCriticalSectionEx[ctx](p: u64, spin: u32, flags: u32) -> u32 {
        if flags & !0x1000000 != 0 {
            return 0;
        }
        k!(
            ctx,
            "InitializeCriticalSectionAndSpinCount",
            &[p, spin.into()],
        ) as u32
    }
}
host_fn! {
    fn OutputDebugStringW(p: *const u16) {
        if !p.is_null() {
            let _ = writeln!(std::io::stderr(), "[halo2] {}", String::from_utf16_lossy(&wide(p)));
        }
    }
}
host_fn! {
    fn GetProcessAffinityMask(proc: u64, process: *mut u64, system: *mut u64) -> u32 {
        if proc != u64::MAX || process.is_null() || system.is_null() {
            return 0;
        }
        let Ok(n) = std::thread::available_parallelism() else {
            return 0;
        };
        let bits = u64::MAX >> (64 - n.get().min(64));
        unsafe {
            process.write_unaligned(bits);
            system.write_unaligned(bits)
        };
        1
    }
}
host_fn! {
    fn InitializeConditionVariable(p: *mut u64) {
        if p.is_null() {
            loud_stop("InitializeConditionVariable null")
        }
        unsafe { p.write_unaligned(0) }
    }
}
host_fn! {
    fn GetSystemMetrics(index: i32) -> i32 {
        // One local borderless display. 2ebfc2 asks for virtual extents,
        // 10c6d5 checks for a remote desktop.
        match index {
            0 | 1 | 78 | 79 => unsafe { hn_win32::user32::hn_w32_system_metric(index & 1) },
            76 | 77 | 0x1000 => 0,
            80 => 1,
            _ => loud_stop(&format!("Halo 2 GetSystemMetrics({index})")),
        }
    }
}
host_fn! {
    fn GetKeyboardState[ctx](p: *mut u8) -> u32 {
        if p.is_null() {
            return 0;
        }
        // hn-win32 has no way to read its key table at once.
        for i in 0..256 {
            let key = call!(ctx, "user32.dll", "GetKeyState", &[i]) as u16;
            unsafe { p.add(i as usize).write(((key >> 8) & 128 | key & 1) as u8) }
        }
        1
    }
}
host_fn! {
    fn GetAsyncKeyState[ctx](i: u32) -> i16 {
        call!(ctx, "user32.dll", "GetKeyState", &[i.into()]) as i16 & i16::MIN
    }
}
host_fn! {
    fn IsWindow[ctx](h: u64) -> u32 {
        let mut rect = [0i32; 4];
        crate::window::rectangle(ctx, h, true, &raw mut rect)
    }
}
host_fn! {
    fn GetConsoleMode[ctx](_h: u64, _p: u64) -> u32 {
        k!(ctx, "SetLastError", &[6]);
        0
    }
}
host_fn! {
    fn GetConsoleCP() -> u32 {
        0
    }
}
host_fn! {
    fn GetConsoleOutputCP() -> u32 {
        0
    }
}
host_fn! {
    fn _access[ctx](p: u64, mode: u32) -> i32 {
        let attr = k!(ctx, "GetFileAttributesA", &[p]) as u32;
        if attr == u32::MAX || mode & !6 != 0 || (mode & 2 != 0 && attr & 1 != 0) {
            -1
        } else {
            0
        }
    }
}
host_fn! {
    fn _mkdir[ctx](p: u64) -> i32 {
        if k!(ctx, "CreateDirectoryA", &[p, 0]) == 0 {
            -1
        } else {
            0
        }
    }
}
macro_rules! unary {($($n:ident),*)=>{$(host_fn!{fn $n(v:f64)->f64{v.$n()}})*}}
unary!(acos, asin, ceil, cos, exp, tan);
host_fn! {
    fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
}
host_fn! {
    fn modff(x: f32, p: *mut f32) -> f32 {
        if p.is_null() {
            loud_stop("modff null")
        }
        unsafe { p.write_unaligned(x.trunc()) }
        if x.is_infinite() {
            0f32.copysign(x)
        } else {
            x.fract().copysign(x)
        }
    }
}
host_fn! {
    fn _dclass(x: f64) -> i16 {
        use std::num::FpCategory::*;
        match x.classify() {
            Nan => 2,
            Infinite => 1,
            Zero => 0,
            Subnormal => -2,
            Normal => -1,
        }
    }
}
fn digits(n: u64, radix: u32, neg: bool) -> Vec<u8> {
    if !(2..=36).contains(&radix) {
        return vec![];
    }
    let mut v = vec![];
    let mut x = n;
    loop {
        v.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(x % u64::from(radix)) as usize]);
        x /= u64::from(radix);
        if x == 0 {
            break;
        }
    }
    if neg {
        v.push(b'-')
    }
    v.reverse();
    v
}
fn signed(v: i32, r: u32) -> Vec<u8> {
    if r == 10 {
        digits(v.unsigned_abs().into(), r, v < 0)
    } else {
        digits(v as u32 as u64, r, false)
    }
}
fn store<T: From<u8> + Copy>(b: Vec<u8>, out: *mut T, cap: usize) -> i32 {
    if out.is_null() || cap == 0 {
        return 22;
    }
    unsafe { out.write(T::from(0)) };
    if b.is_empty() {
        return 22;
    }
    if b.len() >= cap {
        return 34;
    }
    for (i, c) in b.into_iter().chain([0]).enumerate() {
        unsafe { out.add(i).write(T::from(c)) }
    }
    0
}
host_fn! {
    fn _itoa_s(v: i32, out: *mut u8, n: usize, r: u32) -> i32 {
        store(signed(v, r), out, n)
    }
}
host_fn! {
    fn _itow_s(v: i32, out: *mut u16, n: usize, r: u32) -> i32 {
        store(signed(v, r), out, n)
    }
}
host_fn! {
    fn _ltow_s(v: i32, out: *mut u16, n: usize, r: u32) -> i32 {
        store(signed(v, r), out, n)
    }
}
host_fn! {
    fn _itow(v: i32, out: *mut u16, r: u32) -> *mut u16 {
        if store(signed(v, r), out, 34) == 0 {
            out
        } else {
            std::ptr::null_mut()
        }
    }
}
host_fn! {
    fn _ui64tow_s(v: u64, out: *mut u16, n: usize, r: u32) -> i32 {
        store(digits(v, r, false), out, n)
    }
}
host_fn! {
    fn _wtoi(p: *const u16) -> i32 {
        let text = String::from_utf16_lossy(&wide(p));
        let s = text.trim_start();
        let neg = s.starts_with('-');
        let mut n = 0i32;
        for b in s
            .strip_prefix(['+', '-'])
            .unwrap_or(s)
            .bytes()
            .take_while(u8::is_ascii_digit)
        {
            let digit = i32::from(b - b'0');
            n = n
                .saturating_mul(10)
                .saturating_add(if neg { -digit } else { digit });
        }
        n
    }
}
host_fn! {
    fn _strlwr(p: *mut u8) -> *mut u8 {
        if !p.is_null() {
            unsafe {
                let n = CStr::from_ptr(p.cast()).count_bytes();
                std::slice::from_raw_parts_mut(p, n).make_ascii_lowercase()
            }
        }
        p
    }
}
host_fn! {
    fn _wcsupr(p: *mut u16) -> *mut u16 {
        for (i, c) in wide(p).iter().enumerate() {
            if (97..=122).contains(c) {
                unsafe { p.add(i).write_unaligned(*c - 32) }
            }
        }
        p
    }
}
host_fn! {
    fn wcsrchr(p: *const u16, ch: u16) -> u64 {
        let mut b = wide(p);
        b.push(0);
        b.iter()
            .rposition(|&c| c == ch)
            .map_or(0, |i| p.wrapping_add(i) as u64)
    }
}
host_fn! {
    fn wcsncpy(p: *mut u16, s: *const u16, n: usize) -> *mut u16 {
        let mut end = false;
        for i in 0..n {
            unsafe {
                let c = if end { 0 } else { s.add(i).read_unaligned() };
                end = c == 0;
                p.add(i).write_unaligned(c)
            }
        }
        p
    }
}
host_fn! {
    fn wcscspn(p: *const u16, s: *const u16) -> usize {
        let set = wide(s);
        wide(p).iter().take_while(|c| !set.contains(c)).count()
    }
}
host_fn! {
    fn wcsspn(p: *const u16, s: *const u16) -> usize {
        let set = wide(s);
        wide(p).iter().take_while(|c| set.contains(c)).count()
    }
}
host_fn! {
    fn wcspbrk(p: *const u16, s: *const u16) -> u64 {
        let set = wide(s);
        wide(p)
            .iter()
            .position(|c| set.contains(c))
            .map_or(0, |i| p.wrapping_add(i) as u64)
    }
}
host_fn! {
    fn iswcntrl(c: u16) -> u32 {
        u32::from(c <= 31 || c == 127)
    }
}
host_fn! {
    fn iswprint(c: u16) -> u32 {
        u32::from((32..=126).contains(&c))
    }
}
const ADAPTERS: &[&[HostFunction]] = &[
    crate::crt::FUNCTIONS,
    crate::registry::WRITE,
    crate::graphics::DXGI,
    crate::graphics::D3D,
    crate::graphics::GDI,
    crate::window::USER,
    crate::window::STARTUP,
    crate::window::CONTROLS,
    crate::devices::KERNEL,
    crate::devices::SHELL,
    crate::window::DISPLAY,
    crate::keys::USER,
    crate::window::GDI,
    crate::crt::TIME,
    crate::crt::MORE,
    crate::crt::USER,
    crate::digest::FUNCTIONS,
    crate::devices::FUNCTIONS,
    crate::host::ENV,
    crate::system::KERNEL,
    crate::system::SHELL,
    crate::system::PATH,
    crate::sync::KERNEL,
    crate::sync::THREADS,
    crate::sync::OLE,
    host_table! {"oleaut32.dll":SysAllocString,SysFreeString},
    host_table! {"kernel32.dll":GetFileAttributesW,GetFileAttributesExW,SetFileAttributesW,DeleteFileW,CreateDirectoryW,RemoveDirectoryW,MoveFileW,GetCurrentDirectoryW,GetCommandLineW,LoadLibraryExW,CreateSemaphoreExW,InitializeCriticalSectionEx,OutputDebugStringW,GetProcessAffinityMask,GetConsoleCP,GetConsoleOutputCP,GetConsoleMode,InitializeConditionVariable},
    host_table! {"user32.dll":GetSystemMetrics,GetAsyncKeyState,GetKeyboardState,IsWindow},
    host_table! {"ucrtbase.dll":_access,_mkdir,acos,asin,atan2,ceil,cos,exp,modff,tan,_dclass,_itoa_s,_itow_s,_ltow_s,_itow,_ui64tow_s,_wtoi,_strlwr,_wcsupr,wcsncpy,wcscspn,wcsspn,wcspbrk,iswcntrl,iswprint},
    host_table! {"vcruntime140.dll":wcsrchr},
];
pub fn provide() {
    for group in ADAPTERS {
        for &f in *group {
            if !Windows.function(f.dll, f.name).is_some_and(|g| g.finished) {
                hn_win32::provide(&[f]);
            }
        }
    }
    for &f in names::ENGINE.iter().chain(names::COMPANIONS) {
        if Windows.function(f.dll, f.name).is_none() {
            hn_win32::provide(&[f]);
        }
    }
    ordinals();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage() {
        provide();
        assert_eq!(names::ENGINE.len(), 202);
        assert_eq!(EXPORTS.len(), 45);
        let mut ready = 0;
        let host = crate::host::Host(&Windows);
        for f in names::ENGINE {
            let entry = Windows.function(f.dll, f.name).unwrap();
            let bound = host.function(f.dll, f.name).unwrap();
            ready += usize::from(bound.finished);
            if matches!(f.dll, "aticompressdll.dll" | "d3dx11_43.dll") {
                assert!(bound.finished);
            }
            if matches!(
                f.dll,
                "ws2_32.dll" | "iphlpapi.dll" | "aticompressdll.dll" | "d3dx11_43.dll"
            ) {
                assert!(!entry.finished, "{}", f.name)
            }
        }
        println!(
            "247 new imports: {ready} Windows implementations, {} named stops, {} converted exports",
            202 - ready,
            EXPORTS.len()
        );
        if let Some(path) = std::env::var_os("HN_INVENTORY") {
            let data: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let modules = &data["inventory"]["modules"];
            for (key, module) in modules.as_object().unwrap() {
                if !key.starts_with("halo2/") {
                    continue;
                }
                for imp in module["imports"].as_array().unwrap() {
                    let (dll, name) = (imp[0].as_str().unwrap(), imp[1].as_str().unwrap());
                    if !matches!(dll, "mss64.dll" | "bink2w64.dll" | "xaudio2_9redist.dll") {
                        assert!(Windows.function(dll, name).is_some(), "{key}: {dll}!{name}")
                    }
                }
            }
        }
    }
    #[test]
    fn signed_radices() {
        assert_eq!(signed(i32::MIN, 10), b"-2147483648");
        assert_eq!(signed(-1, 16), b"ffffffff");
        let mut b = [9u16; 4];
        assert_eq!(store(signed(1000, 10), b.as_mut_ptr(), 4), 34);
        assert_eq!(b[0], 0);
    }
}

// BSTR is a byte count, then UTF-16 and a terminating zero. Track ownership
// so foreign pointers can never release somebody else's game allocation.
static STRINGS: std::sync::Mutex<std::collections::BTreeSet<u64>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
host_fn! {
    fn SysAllocString(src: *const u16) -> u64 {
        if src.is_null() {
            return 0;
        }
        let text = wide(src);
        let bytes = text.len() * 2;
        let Ok(mem) = Windows.allocate(
            None,
            (bytes + 6) as u64,
            hn_abi::memory::Protection::ReadWrite,
        ) else {
            return 0;
        };
        let out = (mem.address + 4) as *mut u16;
        unsafe {
            (mem.address as *mut u32).write(bytes as u32);
            out.copy_from_nonoverlapping(text.as_ptr(), text.len());
            out.add(text.len()).write(0);
        }
        STRINGS.lock().unwrap().insert(out as u64);
        out as u64
    }
}
host_fn! {
    fn SysFreeString(p: u64) {
        if p != 0 && (!STRINGS.lock().unwrap().remove(&p) || Windows.free(p - 4).is_err()) {
            loud_stop("SysFreeString: unknown BSTR")
        }
    }
}
// PE files encode some imports by number. WSOCK32 and WS2_32 assign
// different numbers even for identically named functions.
fn ordinals() {
    for (dll, entries) in [
        (
            "oleaut32.dll",
            &[(2, "SysAllocString"), (6, "SysFreeString")][..],
        ),
        (
            "ws2_32.dll",
            &[
                (5, "getpeername"),
                (6, "getsockname"),
                (12, "inet_ntoa"),
                (113, "WSACancelBlockingCall"),
            ],
        ),
        (
            "wsock32.dll",
            &[
                (101, "WSAAsyncSelect"),
                (111, "WSAGetLastError"),
                (115, "WSAStartup"),
                (57, "gethostname"),
                (52, "gethostbyname"),
                (23, "socket"),
                (21, "setsockopt"),
                (19, "send"),
                (18, "select"),
                (16, "recv"),
                (15, "ntohs"),
                (13, "listen"),
                (11, "inet_ntoa"),
                (10, "inet_addr"),
                (9, "htons"),
                (12, "ioctlsocket"),
                (4, "connect"),
                (3, "closesocket"),
                (2, "bind"),
                (1, "accept"),
                (151, "__WSAFDIsSet"),
            ],
        ),
    ] {
        for &(id, name) in entries {
            let alias = format!("#{id}");
            if Windows.function(dll, &alias).is_none() {
                let f = Windows
                    .function(dll, name)
                    .unwrap_or_else(|| loud_stop(name));
                hn_win32::provide(&[HostFunction {
                    name: alias.leak(),
                    ..f
                }]);
            }
        }
    }
}

// Fail if a newly unbound API lacks a reviewed reason. These categories
// describe static callers in the pinned release, not observed gameplay.
#[cfg(test)]
fn stop_reason(dll: &str, name: &str) -> &'static str {
    match (dll, name) {
        ("ws2_32.dll" | "wsock32.dll" | "iphlpapi.dll", _) => "offline network exclusion",
        ("kernel32.dll", "RtlUnwindEx") => {
            "Windows exception dispatch, replaced by hn-eh table walk"
        }
        ("ole32.dll", "CoSetProxyBlanket") => "77b886 requires a WMI proxy, unavailable at 77b7aa",
        ("dbghelp.dll", "MiniDumpWriteDump") => "failure reporting only",
        ("shell32.dll", "SHBrowseForFolderA" | "SHGetPathFromIDListA")
        | ("user32.dll", "DialogBoxParamA" | "DialogBoxIndirectParamA") => {
            "IDD_ERROR dialog and diagnostic folder picker"
        }
        ("comdlg32.dll", "GetOpenFileNameA")
        | (
            "user32.dll",
            "CheckDlgButton"
            | "CreateDialogParamA"
            | "EndDialog"
            | "GetDlgItem"
            | "GetDlgItemInt"
            | "GetDlgItemTextA"
            | "IsDlgButtonChecked"
            | "KillTimer"
            | "MessageBeep"
            | "SendDlgItemMessageA"
            | "SetDlgItemInt"
            | "SetDlgItemTextA"
            | "SetTimer",
        ) => "standalone configuration or diagnostic dialog",
        _ => panic!("unreviewed Halo 2 stop {dll}!{name}"),
    }
}

#[test]
fn unresolved_inventory() {
    hn_win32::provide(crate::miles::FUNCTIONS);
    provide();
    let mut report = vec![];
    for (group, items) in [("engine", names::ENGINE), ("companion", names::COMPANIONS)] {
        let mut unresolved = Vec::new();
        for f in items {
            let entry = crate::host::Host(&Windows).function(f.dll, f.name).unwrap();
            if matches!(f.dll, "ws2_32.dll" | "wsock32.dll" | "iphlpapi.dll") {
                assert!(!entry.finished, "{}!{}", f.dll, f.name);
            }
            if !entry.finished {
                unresolved.push(f.name);
                report.push(serde_json::json!({"group":group,"dll":f.dll,"name":f.name,"reason":stop_reason(f.dll,f.name)}));
            }
        }
        println!(
            "{group} unresolved ({}): {}",
            unresolved.len(),
            unresolved.join(" ")
        );
    }
    if let Some(dir) = std::env::var_os("HN_H2_AUDIT") {
        std::fs::write(
            std::path::Path::new(&dir).join("stops.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
}

/// Static evidence for each engine import, including delayed thunks.
/// A matching RIP-relative reference is a lead, never a reachability proof.
#[cfg(test)]
pub(crate) fn audit(h: &hn_image::pe::Headers, b: &[u8]) -> hn_abi::HostResult<()> {
    use hn_image::pe::Bytes;
    use std::collections::BTreeMap;
    let Some(dir) = std::env::var_os("HN_H2_AUDIT") else {
        return Ok(());
    };
    let entries = h.imports(Bytes(b))?;
    let mut refs: BTreeMap<u32, Vec<String>> = entries.iter().map(|i| (i.slot, vec![])).collect();
    for s in h.sections.iter().filter(|s| s.code) {
        let bytes = Bytes(b).slice(s.rva as usize, s.size as usize)?;
        for (off, v) in bytes.windows(6).enumerate() {
            if !(v[0] == 0xff && matches!(v[1], 0x15 | 0x25)
                || matches!(v[0], 0x8b | 0x8d) && v[1] & 0xc7 == 5)
            {
                continue;
            }
            let at = s.rva + off as u32;
            let rel = u32::from_le_bytes(v[2..].try_into().unwrap());
            if let Some(r) = refs.get_mut(&(at + 6).wrapping_add(rel)) {
                r.push(format!("{at:#x}"))
            }
        }
    }
    let mut report = Vec::new();
    for entry in names::ENGINE {
        let imp = entries
            .iter()
            .find(|i| i.dll.eq_ignore_ascii_case(entry.dll) && i.name == entry.name);
        let mut matched = imp;
        if matched.is_none() {
            // Ordinal imports have the same bound call as their aliases.
            let f = Windows.function(entry.dll, entry.name).unwrap();
            matched = entries.iter().find(|i| {
                i.dll.eq_ignore_ascii_case(entry.dll)
                    && i.name.starts_with('#')
                    && Windows
                        .function(&i.dll, &i.name)
                        .is_some_and(|g| std::ptr::fn_addr_eq(f.call, g.call))
            });
        }
        let imp = matched.ok_or_else(|| {
            hn_abi::HostError(format!("inventory mismatch: {}!{}", entry.dll, entry.name))
        })?;
        report.push(serde_json::json!({
            "dll":entry.dll,"name":entry.name,"pe_name":imp.name,"slot":format!("{:#x}",imp.slot),
            "delayed":imp.delayed,"references":refs[&imp.slot],
            "status":if crate::host::Host(&Windows).function(entry.dll,entry.name).unwrap().finished{"bound"}else{"stop-70"}
        }));
    }
    let output = std::path::Path::new(&dir).join("import-audit.json");
    std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap())
        .map_err(|e| hn_abi::HostError(e.to_string()))?;
    Ok(())
}
