//! Classic file enumeration stays inside hn-win32's folder mapping. The
//! engine expects _finddata64i32_t (64-bit time, 32-bit file size).
use crate::imports::{call, k};
use hn_abi::{HostFunction, host_fn, host_table};
use std::ffi::CStr;

fn record(input: &[u8; 320]) -> [u8; 296] {
    let mut data = [0u8; 296];
    data[..4].copy_from_slice(&input[..4]);
    for i in 0..3 {
        let at = 4 + 8 * i;
        let ticks = u64::from_le_bytes(input[at..at + 8].try_into().unwrap());
        let seconds = if ticks == 0 {
            -1
        } else {
            (ticks / 10_000_000) as i64 - 11_644_473_600
        };
        data[at + 4..at + 12].copy_from_slice(&seconds.to_le_bytes());
    }
    data[32..36].copy_from_slice(&input[32..36]);
    data[36..].copy_from_slice(&input[44..304]);
    data
}
host_fn! {
    fn _findfirst64i32[ctx](pattern: u64, out: *mut u8) -> u64 {
        if pattern == 0 || out.is_null() {
            return u64::MAX;
        }
        let mut input = [0u8; 320];
        let handle = k!(ctx, "FindFirstFileA", &[pattern, input.as_mut_ptr() as u64]);
        if handle != u64::MAX {
            unsafe { out.copy_from_nonoverlapping(record(&input).as_ptr(), 296) }
        }
        handle
    }
}
host_fn! {
    fn _findnext64i32[ctx](handle: u64, out: *mut u8) -> i32 {
        let mut input = [0u8; 320];
        if out.is_null() || k!(ctx, "FindNextFileA", &[handle, input.as_mut_ptr() as u64]) == 0 {
            return -1;
        }
        unsafe { out.copy_from_nonoverlapping(record(&input).as_ptr(), 296) };
        0
    }
}
host_fn! {
    fn _findclose[ctx](handle: u64) -> i32 {
        if k!(ctx, "FindClose", &[handle]) == 0 {
            -1
        } else {
            0
        }
    }
}
host_fn! {
    fn _chmod[ctx](path: u64, mode: u32) -> i32 {
        let attrs = k!(ctx, "GetFileAttributesA", &[path]) as u32;
        if attrs == u32::MAX || mode & !0x180 != 0 {
            return -1;
        }
        let next = if mode & 0x80 != 0 {
            attrs & !1
        } else {
            attrs | 1
        };
        if k!(ctx, "SetFileAttributesA", &[path, next.into()]) == 0 {
            -1
        } else {
            0
        }
    }
}
host_fn! {
    fn setlocale(category: i32, name: *const i8) -> *const i8 {
        if !(0..=5).contains(&category) {
            return std::ptr::null();
        }
        if !name.is_null() {
            let requested = unsafe { CStr::from_ptr(name) }.to_bytes();
            if !matches!(requested, b"" | b"C" | b"POSIX") {
                return std::ptr::null();
            }
        }
        c"C".as_ptr()
    }
}
host_fn! {
    fn _wcsicoll[ctx](a: u64, b: u64) -> i32 {
        call!(ctx, "ucrtbase.dll", "_wcsicmp", &[a, b]) as i32
    }
}
/// The caller guarantees a writable destination of cap elements and either
/// a terminated source or count readable elements. Never read past count.
unsafe fn append<T: Copy + Default + Eq>(
    dest: *mut T,
    cap: usize,
    src: *const T,
    count: usize,
) -> i32 {
    if dest.is_null() || cap == 0 {
        return 22;
    }
    let zero = T::default();
    let mut i = 0;
    while i < cap && unsafe { dest.add(i).read() } != zero {
        i += 1
    }
    if i == cap || (src.is_null() && count != 0) {
        unsafe { dest.write(zero) };
        return 22;
    }
    for j in 0..count {
        let v = unsafe { src.add(j).read() };
        if v == zero {
            break;
        }
        if i + 1 == cap {
            if count == usize::MAX {
                unsafe { dest.add(i).write(zero) };
                return 80;
            }
            unsafe { dest.write(zero) };
            return 34;
        }
        unsafe { dest.add(i).write(v) };
        i += 1;
    }
    unsafe { dest.add(i).write(zero) };
    0
}
host_fn! {
    fn strncat_s(dest: *mut u8, cap: usize, src: *const u8, count: usize) -> i32 {
        unsafe { append(dest, cap, src, count) }
    }
}
host_fn! {
    fn wcscat_s(dest: *mut u16, cap: usize, src: *const u16) -> i32 {
        unsafe { append(dest, cap, src, usize::MAX - 1) }
    }
}
// The C locale maps ASCII and refuses bytes outside its repertoire.
unsafe fn convert<I: Copy + Default + Into<u32>, O: Copy + Default + From<u8>>(
    written: *mut usize,
    out: *mut O,
    cap: usize,
    src: *const I,
    count: usize,
) -> i32 {
    if !written.is_null() {
        unsafe { written.write_unaligned(0) }
    }
    if out.is_null() != (cap == 0) || src.is_null() {
        return 22;
    }
    let mut i = 0;
    if !out.is_null() {
        unsafe { out.write(O::default()) }
    }
    let mut result = 0;
    while i < count || out.is_null() {
        let c = unsafe { src.add(i).read() }.into();
        if c == 0 {
            break;
        }
        if c > 127 {
            if !out.is_null() {
                unsafe { out.write(O::default()) }
            }
            return 42;
        }
        if !out.is_null() {
            if i + 1 >= cap {
                if count == usize::MAX {
                    result = 80;
                    break;
                }
                unsafe { out.write(O::default()) };
                return 34;
            }
            unsafe { out.add(i).write(O::from(c as u8)) }
        }
        i += 1;
    }
    if !out.is_null() {
        unsafe { out.add(i).write(O::default()) }
    }
    if !written.is_null() {
        unsafe { written.write_unaligned(i + 1) }
    }
    result
}
host_fn! {
    fn mbstowcs_s(n: *mut usize, out: *mut u16, cap: usize, src: *const u8, count: usize) -> i32 {
        unsafe { convert(n, out, cap, src, count) }
    }
}
host_fn! {
    fn wcstombs_s(n: *mut usize, out: *mut u8, cap: usize, src: *const u16, count: usize) -> i32 {
        unsafe { convert(n, out, cap, src, count) }
    }
}
pub const FUNCTIONS: &[HostFunction] = host_table! {"ucrtbase.dll":_findfirst64i32,_findnext64i32,_findclose,_chmod,setlocale,_wcsicoll,strncat_s,wcscat_s,mbstowcs_s,wcstombs_s};
#[test]
fn find_record() {
    let mut entry = [0; 320];
    entry[44..49].copy_from_slice(b"a.map");
    entry[4..12].copy_from_slice(&116444736010000000u64.to_le_bytes());
    let data = record(&entry);
    assert_eq!(data[8], 1);
    assert_eq!(&data[36..42], b"a.map\0");
}
#[test]
fn conversion() {
    let mut buf = [0u16; 4];
    let mut n = 0;
    unsafe {
        assert_eq!(
            convert(
                &mut n,
                buf.as_mut_ptr(),
                4,
                c"hi".as_ptr().cast::<u8>(),
                usize::MAX
            ),
            0
        );
        assert_eq!(n, 3);
        assert_eq!(buf, [104, 105, 0, 0]);
        assert_eq!(
            append(buf.as_mut_ptr(), 4, [33, 33, 0].as_ptr(), usize::MAX),
            80
        );
    }
    assert_eq!(buf, [104, 105, 33, 0]);
}

host_fn! {
    fn _tzset() {
        unsafe extern "C" {
            fn tzset();
        }
        // Refresh libc's local zone. No TZ environment modification.
        unsafe { tzset() }
    }
}
thread_local! {static LOCAL:std::cell::UnsafeCell<[i32;9]>=const{std::cell::UnsafeCell::new([0;9])};}
host_fn! {
    fn _localtime64[ctx](time: u64) -> u64 {
        LOCAL.with(|buf| {
            let p = buf.get() as u64;
            if call!(ctx, "ucrtbase.dll", "_localtime64_s", &[p, time]) == 0 {
                p
            } else {
                0
            }
        })
    }
}
host_fn! {
    fn __stdio_common_vsnprintf_s[ctx](
        opts: u64,
        out: *mut u8,
        cap: usize,
        limit: usize,
        fmt: u64,
        locale: u64,
        args: u64,
    ) -> i32 {
        if out.is_null() || cap == 0 || fmt == 0 {
            return -1;
        }
        let room = (cap - 1).min(limit);
        let n = call!(
            ctx,
            "ucrtbase.dll",
            "__stdio_common_vsprintf",
            &[opts | 2, out as u64, (room + 1) as u64, fmt, locale, args],
        ) as i32;
        if n < 0 || n as usize > room {
            if limit != usize::MAX && limit >= cap {
                unsafe { out.write(0) }
            }
            return -1;
        }
        n
    }
}
// Sole call at 6a7231 consumes two ignored tokens followed by whitespace.
// Keep the first non-space byte for the immediately following fgets.
host_fn! {
    fn __stdio_common_vfscanf[ctx](_opts: u64, file: u64, fmt: *const i8, _locale: u64, _args: u64) -> i32 {
        if file == 0 || fmt.is_null() {
            return -1;
        }
        if unsafe { CStr::from_ptr(fmt) }.to_bytes() != b"%*s\n%*s\n" {
            hn_abi::loud_stop("Halo 2 __stdio_common_vfscanf format")
        }
        let mut tokens = 0;
        let mut inside = false;
        loop {
            let before = call!(ctx, "ucrtbase.dll", "ftell", &[file]);
            let mut c = 0u8;
            if call!(
                ctx,
                "ucrtbase.dll",
                "fread",
                &[&raw mut c as u64, 1, 1, file],
            ) != 1
            {
                return if tokens == 0 { -1 } else { 0 };
            }
            if c.is_ascii_whitespace() {
                inside = false
            } else if !inside {
                if tokens == 2 {
                    if (before as i32) < 0
                        || call!(ctx, "ucrtbase.dll", "fseek", &[file, before, 0]) != 0
                    {
                        return -1;
                    }
                    return 0;
                }
                inside = true;
                tokens += 1;
            }
        }
    }
}
host_fn! {
    fn wsprintfA[ctx](out: u64, fmt: u64, a: u64, b: u64) -> i32 {
        if fmt == 0 || out == 0 {
            return 0;
        }
        // The variadic list begins with r8/r9 in their home slots, then stack arguments.
        let ap = unsafe { ((*ctx).rsp as *mut u64).add(3) };
        unsafe {
            ap.write(a);
            ap.add(1).write(b)
        }
        call!(
            ctx,
            "ucrtbase.dll",
            "__stdio_common_vsprintf",
            &[0, out, 1024, fmt, 0, ap as u64],
        ) as i32
    }
}
host_fn! {
    fn lstrcatA(dst: *mut i8, src: *const i8) -> u64 {
        if dst.is_null() || src.is_null() {
            return 0;
        }
        unsafe {
            let n = CStr::from_ptr(dst).count_bytes();
            let m = CStr::from_ptr(src).count_bytes();
            dst.add(n).copy_from(src, m + 1);
        }
        dst as u64
    }
}
host_fn! {
    fn GetProfileStringA(app: u64, key: u64, default: *const i8, out: *mut u8, cap: u32) -> u32 {
        // No WIN.INI sections in the isolated guest. Miles supplies its
        // fallback device string at 2c282.
        if out.is_null() || cap == 0 {
            return 0;
        }
        let mut s = if default.is_null() || app == 0 || key == 0 {
            &[][..]
        } else {
            unsafe { CStr::from_ptr(default) }.to_bytes()
        };
        while s.last() == Some(&b' ') {
            s = &s[..s.len() - 1]
        }
        let len = s.len().min(cap as usize - 1);
        unsafe {
            out.copy_from(s.as_ptr(), len);
            out.add(len).write(0);
            if (app == 0 || key == 0) && cap > 1 {
                out.add(1).write(0)
            }
        }
        len as u32
    }
}
fn cmp(a: &[u16], b: &[u16], flags: u32) -> i32 {
    let fold = |s: &[u16]| {
        let s = String::from_utf16_lossy(s);
        if flags & 1 != 0 { s.to_lowercase() } else { s }
    };
    match fold(a).cmp(&fold(b)) {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
        std::cmp::Ordering::Greater => 3,
    }
}
host_fn! {
    fn CompareStringW(_locale: u32, flags: u32, a: *const u16, n: i32, b: *const u16, m: i32) -> i32 {
        if a.is_null() || b.is_null() {
            return 0;
        }
        let text = |p: *const u16, len: i32| {
            if len < 0 {
                crate::imports::wide(p)
            } else {
                (0..len as usize)
                    .map(|i| unsafe { p.add(i).read_unaligned() })
                    .collect()
            }
        };
        cmp(&text(a, n), &text(b, m), flags)
    }
}
host_fn! {
    fn CompareStringA[ctx](_locale: u32, flags: u32, a: u64, n: i32, b: u64, m: i32) -> i32 {
        if a == 0 || b == 0 {
            return 0;
        }
        let text = |p: u64, len: i32| {
            if len == 0 {
                return Some(vec![]);
            }
            let n = k!(ctx, "MultiByteToWideChar", &[0, 0, p, len as u64, 0, 0]);
            if n == 0 || n > 1 << 24 {
                return None;
            }
            let mut dst = vec![0u16; n as usize];
            if k!(
                ctx,
                "MultiByteToWideChar",
                &[0, 0, p, len as u64, dst.as_mut_ptr() as u64, n],
            ) != n
            {
                return None;
            }
            if len < 0 {
                dst.pop();
            }
            Some(dst)
        };
        match (text(a, n), text(b, m)) {
            (Some(x), Some(y)) => cmp(&x, &y, flags),
            _ => 0,
        }
    }
}
host_fn! {
    fn LocaleNameToLCID[ctx](name: *const u16, _flags: u32) -> u32 {
        if name.is_null() {
            return 0x409;
        }
        match String::from_utf16_lossy(&crate::imports::wide(name))
            .to_ascii_lowercase()
            .as_str()
        {
            "" => 0x7f,
            "en" | "en-us" => 0x409,
            "de" | "de-de" => 0x407,
            "fr" | "fr-fr" => 0x40c,
            "es" | "es-es" => 0xc0a,
            "es-mx" => 0x80a,
            "it" | "it-it" => 0x410,
            "ja" | "ja-jp" => 0x411,
            "ko" | "ko-kr" => 0x412,
            "zh-tw" | "zh-hant" => 0x404,
            "zh-cn" | "zh-hans" => 0x804,
            "pt-br" => 0x416,
            "ru" | "ru-ru" => 0x419,
            "pl" | "pl-pl" => 0x415,
            "en-gb" => 0x809,
            _ => {
                k!(ctx, "SetLastError", &[87]);
                0
            }
        }
    }
}
pub const TIME: &[HostFunction] = host_table! {"ucrtbase.dll":_tzset,_localtime64,__stdio_common_vsnprintf_s,__stdio_common_vfscanf};
pub const MORE: &[HostFunction] = host_table! {"kernel32.dll":lstrcatA,GetProfileStringA,CompareStringW,CompareStringA,LocaleNameToLCID};
pub const USER: &[HostFunction] = host_table! {"user32.dll":wsprintfA};
