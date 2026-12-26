//! US-layout keys used by 0x6d06cc (MAPVK_VK_TO_CHAR), the key binder
//! and TranslateMessage. Input is guest-local. Never inject Mac events.
use crate::imports::{call, k};
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};
const SYMBOLS: &[(u8, u8, u8)] = &[
    (186, b';', b':'),
    (187, b'=', b'+'),
    (188, b',', b'<'),
    (189, b'-', b'_'),
    (190, b'.', b'>'),
    (191, b'/', b'?'),
    (192, b'`', b'~'),
    (219, b'[', b'{'),
    (220, b'\\', b'|'),
    (221, b']', b'}'),
    (222, b'\'', b'"'),
];
pub(crate) fn character(key: u32, shift: bool, caps: bool) -> Option<u8> {
    let v = u8::try_from(key).ok()?;
    Some(match v {
        8 | 9 | 13 | 27 | 32 => v,
        b'A'..=b'Z' => {
            if shift ^ caps {
                v
            } else {
                v + 32
            }
        }
        b'0'..=b'9' => {
            if shift {
                b")!@#$%^&*("[(v - b'0') as usize]
            } else {
                v
            }
        }
        96..=105 => v - 96 + b'0',
        106 => b'*',
        107 => b'+',
        109 => b'-',
        110 => b'.',
        111 => b'/',
        _ => {
            let (_, plain, other) = *SYMBOLS.iter().find(|&&(code, _, _)| code == v)?;
            if shift { other } else { plain }
        }
    })
}
host_fn! {
    fn MapVirtualKeyA(code: u32, kind: u32) -> u32 {
        if kind != 2 {
            loud_stop("Halo 2 MapVirtualKeyA: not VK_TO_CHAR")
        }
        character(code, false, true).map_or(0, u32::from)
    }
}
host_fn! {
    fn VkKeyScanW(ch: u16) -> i16 {
        for shift in [false, true] {
            for key in (0..=255).filter(|k| !(96..=111).contains(k)) {
                if character(key, shift, false).map(u16::from) == Some(ch) {
                    return key as i16 + if shift { 256 } else { 0 };
                }
            }
        }
        -1
    }
}
host_fn! {
    fn ToUnicode(key: u32, scan: u32, state: *const u8, out: *mut u16, n: i32, flags: u32) -> i32 {
        if state.is_null() || out.is_null() || n < 1 || (scan & 0x8000 != 0 && flags & 2 == 0) {
            return 0;
        }
        let pressed = |k| unsafe { state.add(k).read() & 128 != 0 };
        let Some(mut ch) = character(key, pressed(16), unsafe { state.add(20).read() & 1 != 0 }) else {
            return 0;
        };
        if pressed(17) && ch.is_ascii_alphabetic() {
            ch &= 31
        }
        unsafe { out.write_unaligned(ch.into()) };
        1
    }
}
host_fn! {
    fn SendInput[ctx](count: u32, events: *const u8, size: i32) -> u32 {
        if events.is_null() || size != 40 || count > 4096 {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        }
        let h = call!(ctx, "user32.dll", "GetFocus", &[]);
        if h == 0 {
            return 0;
        }
        for i in 0..count {
            let p = events.wrapping_add(40 * i as usize);
            let (ty, v, flags) = unsafe {
                (
                    p.cast::<u32>().read_unaligned(),
                    p.add(8).cast::<u16>().read_unaligned(),
                    p.add(12).cast::<u32>().read_unaligned(),
                )
            };
            if ty != 1 || v > 255 || flags & !3 != 0 {
                loud_stop("Halo 2 SendInput: unsupported guest event")
            }
            let down = flags & 2 == 0;
            let code = if down { 0x100 } else { 0x101 };
            if call!(
                ctx,
                "user32.dll",
                "PostMessageA",
                &[h, code, v.into(), if down { 1 } else { 0xc0000001 }],
            ) == 0
            {
                return i;
            }
            hn_win32::user32::set_key(v as u8, down);
        }
        count
    }
}
pub const USER: &[HostFunction] =
    host_table! {"user32.dll":MapVirtualKeyA,VkKeyScanW,ToUnicode,SendInput};
#[test]
fn layout() {
    assert_eq!(character(65, false, false), Some(b'a'));
    assert_eq!(character(65, true, true), Some(b'a'));
    assert_eq!(character(49, true, false), Some(b'!'));
    assert_eq!(character(222, true, false), Some(b'"'));
    assert_eq!(character(255, true, false), None);
}
