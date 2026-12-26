//! Halo 2's file and process queries. All opens and writes go through the
//! shared Windows sandbox. Never change the Mac's current directory.
use crate::imports::{k, wide};
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table, loud_stop};
use std::ffi::CStr;
fn fail(ctx: *mut GuestCtx, e: u32) -> u32 {
    k!(ctx, "SetLastError", &[e.into()]);
    0
}
host_fn! {
    fn GlobalFree[ctx](h: u64) -> u64 {
        k!(ctx, "LocalFree", &[h])
    }
}
host_fn! {
    fn GlobalMemoryStatusEx[ctx](out: *mut u64) -> u32 {
        if out.is_null() || unsafe { out.cast::<u32>().read_unaligned() } != 64 {
            return fail(ctx, 87);
        }
        let mut values = [0u64; 8];
        k!(ctx, "GlobalMemoryStatus", &[values.as_mut_ptr() as u64]);
        values[0] = (values[0] & !0xffffffff) | 64;
        unsafe { out.copy_from_nonoverlapping(values.as_ptr(), 8) };
        1
    }
}
host_fn! {
    fn GetOverlappedResult[ctx](h: u64, ov: *const u64, out: *mut u32, wait: u32) -> u32 {
        if ov.is_null() || out.is_null() {
            return fail(ctx, 87);
        }
        let status = || unsafe { ov.read_unaligned() } as u32;
        if status() == 259 {
            if wait == 0 {
                return fail(ctx, 996);
            }
            let event = unsafe { ov.add(3).read_unaligned() } & !1;
            if k!(
                ctx,
                "WaitForSingleObject",
                &[if event == 0 { h } else { event }, u32::MAX.into()],
            ) != 0
            {
                return 0;
            }
        }
        unsafe { out.write_unaligned(ov.add(1).read_unaligned() as u32) };
        match status() {
            0 => 1,
            259 => fail(ctx, 996),
            0xc0000011 => fail(ctx, 38),
            0xc0000120 => fail(ctx, 995),
            _ => fail(ctx, 1117),
        }
    }
}
host_fn! {
    fn CopyFileA[ctx](from: u64, to: u64, exclusive: u32) -> u32 {
        if from == 0 || to == 0 {
            return fail(ctx, 87);
        }
        let src = k!(ctx, "CreateFileA", &[from, 0x80000000, 1, 0, 3, 0x80, 0]);
        if src == u64::MAX {
            return 0;
        }
        let dst = k!(
            ctx,
            "CreateFileA",
            &[
                to,
                0x40000000,
                0,
                0,
                if exclusive != 0 { 1 } else { 2 },
                0x80,
                0,
            ],
        );
        let ok = if dst == u64::MAX {
            0
        } else {
            let mut buf = vec![0u8; 65536];
            let p = buf.as_mut_ptr() as u64;
            loop {
                let (mut got, mut wrote) = (0u32, 0u32);
                if k!(ctx, "ReadFile", &[src, p, 65536, &raw mut got as u64, 0]) == 0 {
                    break 0;
                }
                if got == 0 {
                    break 1;
                }
                if k!(
                    ctx,
                    "WriteFile",
                    &[dst, p, got.into(), &raw mut wrote as u64, 0],
                ) == 0
                    || wrote != got
                {
                    break 0;
                }
            }
        };
        let err = k!(ctx, "GetLastError", &[]);
        if dst != u64::MAX {
            k!(ctx, "CloseHandle", &[dst]);
        }
        k!(ctx, "CloseHandle", &[src]);
        if ok == 0 {
            k!(ctx, "SetLastError", &[err]);
        }
        ok
    }
}
fn absolute(cwd: &str, name: &str) -> Option<String> {
    let path = name.replace('/', "\\");
    let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
    if path.is_empty() || path.starts_with("\\\\") {
        return None;
    }
    let tail = if path.get(..2).is_some_and(|x| x.eq_ignore_ascii_case("C:")) {
        &path[2..]
    } else {
        path
    };
    if tail.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    if !tail.starts_with('\\') {
        parts.extend(cwd.get(3..)?.split('\\').filter(|x| !x.is_empty()))
    }
    for part in tail.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut result = format!("C:\\{}", parts.join("\\"));
    if tail.ends_with('\\') && !parts.is_empty() {
        result.push('\\')
    }
    Some(result)
}
fn cwd(ctx: *mut GuestCtx) -> String {
    let mut buf = [0u8; 1024];
    let n = k!(
        ctx,
        "GetCurrentDirectoryA",
        &[1024, buf.as_mut_ptr() as u64],
    ) as usize;
    if !(3..1024).contains(&n) {
        loud_stop("Halo 2: current directory")
    }
    String::from_utf8_lossy(&buf[..n]).into_owned()
}
fn emit<T: Copy + Default + PartialEq + From<u8>>(
    s: &[T],
    cap: u32,
    out: *mut T,
    file: *mut *mut T,
) -> u32 {
    if out.is_null() || s.len() >= cap as usize {
        return s.len() as u32 + 1;
    }
    unsafe {
        out.copy_from_nonoverlapping(s.as_ptr(), s.len());
        out.add(s.len()).write(T::default());
        if !file.is_null() {
            let start = s
                .iter()
                .rposition(|&v| v == T::from(b'\\'))
                .map_or(0, |i| i + 1);
            file.write_unaligned(if start < s.len() {
                out.add(start)
            } else {
                std::ptr::null_mut()
            });
        }
    }
    s.len() as u32
}
host_fn! {
    fn GetFullPathNameA[ctx](src: *const i8, cap: u32, out: *mut u8, file: *mut *mut u8) -> u32 {
        if src.is_null() {
            return fail(ctx, 87);
        }
        let input = unsafe { CStr::from_ptr(src) }.to_string_lossy();
        match absolute(&cwd(ctx), &input) {
            Some(s) => emit(s.as_bytes(), cap, out, file),
            None => fail(ctx, 123),
        }
    }
}
host_fn! {
    fn GetFullPathNameW[ctx](src: *const u16, cap: u32, out: *mut u16, file: *mut *mut u16) -> u32 {
        if src.is_null() {
            return fail(ctx, 87);
        }
        match absolute(&cwd(ctx), &String::from_utf16_lossy(&wide(src))) {
            Some(s) => emit(&s.encode_utf16().collect::<Vec<_>>(), cap, out, file),
            None => fail(ctx, 123),
        }
    }
}
host_fn! {
    fn SetCurrentDirectoryA[ctx](src: *const i8) -> u32 {
        if src.is_null() {
            return fail(ctx, 87);
        }
        let input = unsafe { CStr::from_ptr(src) }.to_string_lossy();
        let current = cwd(ctx);
        if absolute(&current, &input).is_some_and(|p| {
            p.trim_end_matches('\\')
                .eq_ignore_ascii_case(current.trim_end_matches('\\'))
        }) {
            return 1;
        }
        fail(ctx, 5)
    }
}
host_fn! {
    fn SHGetFolderPathW(_hwnd: u64, folder: u32, token: u64, flags: u32, out: *mut u16) -> u32 {
        if out.is_null() || token != 0 || flags > 1 {
            return 0x80070057;
        }
        let path = match folder & 255 {
            5 => r"C:\Users\Player\Documents",
            26 => r"C:\Users\Player\AppData\Roaming",
            28 => r"C:\Users\Player\AppData\Local",
            35 => r"C:\ProgramData",
            40 => r"C:\Users\Player",
            _ => return 0x80070057,
        };
        emit(
            &path.encode_utf16().collect::<Vec<_>>(),
            260,
            out,
            std::ptr::null_mut(),
        );
        0
    }
}
host_fn! {
    fn PathAppendW(path: *mut u16, part: *const u16) -> u32 {
        if path.is_null() || part.is_null() {
            return 0;
        }
        let mut s = wide(path);
        let p = wide(part);
        if !s.is_empty() && !s.ends_with(&[92]) {
            s.push(92)
        }
        s.extend(p.into_iter().skip_while(|&c| c == 92));
        if s.len() >= 260 {
            return 0;
        }
        emit(&s, 260, path, std::ptr::null_mut());
        1
    }
}
host_fn! {
    fn GetComputerNameA[ctx](out: *mut u8, cap: *mut u32) -> u32 {
        // Offline guest identity, never the owner's Mac hostname.
        let name = b"HaloNative";
        if cap.is_null() {
            return fail(ctx, 87);
        }
        let n = unsafe { cap.read_unaligned() };
        let count = emit(name, n, out, std::ptr::null_mut());
        unsafe { cap.write_unaligned(count) };
        if count > name.len() as u32 {
            fail(ctx, 111)
        } else {
            1
        }
    }
}
host_fn! {
    fn GetDiskFreeSpaceExA[ctx](
        name: *const i8,
        available: *mut u64,
        total: *mut u64,
        free: *mut u64,
    ) -> u32 {
        unsafe extern "C" {
            fn k32_to_host(p: *const i8, buf: *mut i8) -> i32;
        }
        let path = if name.is_null() { c".".as_ptr() } else { name };
        let mut buf = [0i8; 1024];
        let mut stats = std::mem::MaybeUninit::uninit();
        unsafe {
            if k32_to_host(path, buf.as_mut_ptr()) == 0
                || libc::statfs(buf.as_ptr(), stats.as_mut_ptr()) != 0
            {
                return fail(ctx, 3);
            }
            let stats = stats.assume_init();
            for (p, n) in [
                (available, stats.f_bavail),
                (total, stats.f_blocks),
                (free, stats.f_bfree),
            ] {
                if !p.is_null() {
                    p.write_unaligned(n.saturating_mul(stats.f_bsize as u64))
                }
            }
        }
        1
    }
}
host_fn! {
    fn RtlPcToFileHeader(addr: u64, out: *mut u64) -> u64 {
        if out.is_null() {
            return 0;
        }
        let base = hn_image::Loader.image_at(addr).map_or(0, |i| i.base());
        unsafe { out.write_unaligned(base) };
        base
    }
}
host_fn! {
    fn K32EnumProcessModulesEx[ctx](
        process: u64,
        out: *mut u64,
        bytes: u32,
        needed: *mut u32,
        filter: u32,
    ) -> u32 {
        if process != u64::MAX || needed.is_null() || filter > 3 || (bytes != 0 && out.is_null()) {
            return fail(ctx, 87);
        }
        let mut bases: Vec<_> = hn_image::Loader
            .images()
            .filter(|_| filter != 1)
            .map(|i| i.base())
            .collect();
        bases.sort_by_key(|b| *b != crate::FILES[0].base);
        unsafe { needed.write_unaligned(bases.len() as u32 * 8) };
        for (i, b) in bases.into_iter().take(bytes as usize / 8).enumerate() {
            unsafe { out.add(i).write_unaligned(b) }
        }
        1
    }
}
pub const KERNEL: &[HostFunction] = host_table! {"kernel32.dll":K32GetProcessMemoryInfo,GetTimeZoneInformation,GetFullPathNameA,GetFullPathNameW,GetDiskFreeSpaceExA,GetOverlappedResult,GlobalFree,GlobalMemoryStatusEx,CopyFileA,SetCurrentDirectoryA,GetComputerNameA,RtlPcToFileHeader,K32EnumProcessModulesEx};
pub const SHELL: &[HostFunction] = host_table! {"shell32.dll":SHGetFolderPathW};
pub const PATH: &[HostFunction] = host_table! {"shlwapi.dll":PathAppendW};
#[test]
fn path_rules() {
    assert_eq!(
        absolute(r"C:\Halo\halo2", r"..\a/./b").unwrap(),
        r"C:\Halo\a\b"
    );
    assert_eq!(absolute(r"C:\Halo", r"\..\folder").unwrap(), r"C:\folder");
    assert!(absolute(r"C:\Halo", r"\\server\e").is_none());
    let mut result = [0u8; 9];
    let mut file = std::ptr::null_mut();
    assert_eq!(emit(br"C:\a\bb", 8, result.as_mut_ptr(), &raw mut file), 7);
    assert_eq!(file, result.as_mut_ptr().wrapping_add(5));
}

// 0xc85f1 and 0x10ba94 read WorkingSetSize at offset 16.
host_fn! {
    fn K32GetProcessMemoryInfo[ctx](h: u64, out: *mut u64, n: u32) -> u32 {
        if h != u64::MAX || out.is_null() || n < 72 {
            return fail(ctx, 87);
        }
        let mut data = std::mem::MaybeUninit::<libc::mach_task_basic_info>::uninit();
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        unsafe {
            unsafe extern "C" {
                static mach_task_self_: libc::mach_port_t;
            }
            if libc::task_info(
                mach_task_self_,
                libc::MACH_TASK_BASIC_INFO,
                data.as_mut_ptr().cast(),
                &mut count,
            ) != 0
                || count != libc::MACH_TASK_BASIC_INFO_COUNT
                || libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0
            {
                return fail(ctx, 31);
            }
            let info = data.assume_init();
            let u = usage.assume_init();
            let mut values = [0u64; 9];
            values[0] = 72 | (((u.ru_minflt + u.ru_majflt) as u64) << 32);
            values[1] = info.resident_size_max;
            values[2] = info.resident_size;
            out.copy_from_nonoverlapping(values.as_ptr(), values.len());
        }
        1
    }
}
// Miles' CRT reads the two GMT biases. Resolve the transition instants for
// this calendar year using localtime, without touching the Mac's time zone.
fn local(t: i64) -> Option<libc::tm> {
    let mut tm = std::mem::MaybeUninit::uninit();
    unsafe {
        if libc::localtime_r(&t, tm.as_mut_ptr()).is_null() {
            None
        } else {
            Some(tm.assume_init())
        }
    }
}
fn zone(now: i64) -> Option<([u8; 172], u32)> {
    let current = local(now)?;
    let mut out = [0u8; 172];
    let mut jan = current;
    jan.tm_mon = 0;
    jan.tm_mday = 1;
    jan.tm_hour = 0;
    jan.tm_min = 0;
    jan.tm_sec = 0;
    jan.tm_isdst = -1;
    let mut at = unsafe { libc::mktime(&mut jan) };
    let mut before = local(at)?;
    let mut biases = [-before.tm_gmtoff / 60; 2];
    let mut changed = false;
    for _ in 0..367 {
        let next = at + 86400;
        let after = local(next)?;
        if after.tm_isdst != before.tm_isdst {
            let (mut lo, mut hi) = (at, next);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if local(mid)?.tm_isdst == before.tm_isdst {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            let mut transition = std::mem::MaybeUninit::uninit();
            let t = hi + before.tm_gmtoff;
            let w = unsafe {
                if libc::gmtime_r(&t, transition.as_mut_ptr()).is_null() {
                    return None;
                }
                transition.assume_init()
            };
            if w.tm_year != current.tm_year {
                break;
            }
            let which = usize::from(after.tm_isdst > 0);
            biases[which] = -after.tm_gmtoff / 60;
            let start = 68 + 84 * which;
            for (dst, v) in out[start..start + 16]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip([
                    w.tm_year + 1900,
                    w.tm_mon + 1,
                    w.tm_wday,
                    w.tm_mday,
                    w.tm_hour,
                    w.tm_min,
                    w.tm_sec,
                    0,
                ])
            {
                *dst = (v as u16).to_le_bytes();
            }
            changed = true;
        }
        at = next;
        before = after;
    }
    out[..4].copy_from_slice(&(biases[0] as i32).to_le_bytes());
    out[168..].copy_from_slice(&((biases[1] - biases[0]) as i32).to_le_bytes());
    Some((
        out,
        if changed {
            1 + u32::from(current.tm_isdst > 0)
        } else {
            0
        },
    ))
}
host_fn! {
    fn GetTimeZoneInformation(out: *mut u8) -> u32 {
        if out.is_null() {
            return u32::MAX;
        }
        let Some((info, id)) = zone(unsafe { libc::time(std::ptr::null_mut()) }) else {
            return u32::MAX;
        };
        unsafe { out.copy_from_nonoverlapping(info.as_ptr(), info.len()) };
        id
    }
}
#[test]
fn offsets_agree_with_localtime() {
    for t in [1_768_435_200, 1_784_160_000] {
        let (buf, id) = zone(t).unwrap();
        let bias = |i| i32::from_le_bytes(buf[i..i + 4].try_into().unwrap());
        let minutes = bias(0) + if id == 2 { bias(168) } else { 0 };
        assert_eq!(-i64::from(minutes) * 60, local(t).unwrap().tm_gmtoff);
    }
}
