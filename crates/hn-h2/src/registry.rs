//! Process-local registry writes. Preserve shared Windows registry reads for
//! keys outside this overlay. No settings or files on the Mac are changed.
use crate::imports::call;
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table};
use std::{
    collections::BTreeMap,
    ffi::CStr,
    sync::{LazyLock, Mutex},
};
type Values = BTreeMap<String, Option<(u32, Vec<u8>)>>;
#[derive(Default)]
struct Keys {
    keys: BTreeMap<String, Values>,
    handles: BTreeMap<u64, String>,
    next: u64,
}
static KEYS: LazyLock<Mutex<Keys>> = LazyLock::new(Default::default);
fn string(p: u64) -> String {
    if p == 0 {
        return String::new();
    }
    unsafe { CStr::from_ptr(p as *const i8) }
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn path(keys: &Keys, root: u64, sub: u64) -> Option<String> {
    let mut s = match root as u32 {
        n @ 0x80000000..=0x80000006 => format!("{n:x}"),
        _ => keys.handles.get(&root)?.clone(),
    };
    let child = string(sub);
    let child = child.trim_matches('\\');
    if !child.is_empty() {
        s.push('\\');
        s.push_str(child)
    }
    Some(s)
}
fn open(root: u64, sub: u64, out: *mut u64, create: bool, disp: *mut u32) -> Option<u32> {
    if out.is_null() {
        return Some(87);
    }
    let mut keys = KEYS.lock().unwrap();
    let path = path(&keys, root, sub)?;
    let exists = keys.keys.contains_key(&path);
    if !exists && !create {
        return None;
    }
    keys.keys.entry(path.clone()).or_default();
    keys.next += 1;
    let handle = 0x4842_0000_0000 + keys.next;
    keys.handles.insert(handle, path);
    unsafe {
        out.write_unaligned(handle);
        if !disp.is_null() {
            disp.write_unaligned(if exists { 2 } else { 1 })
        }
    }
    Some(0)
}
host_fn! {
    fn RegCreateKeyExA(
        root: u64,
        sub: u64,
        res: u32,
        _class: u64,
        options: u32,
        _access: u32,
        _sa: u64,
        out: *mut u64,
        disp: *mut u32,
    ) -> u32 {
        if res != 0 || options > 1 {
            return 87;
        }
        open(root, sub, out, true, disp).unwrap_or(6)
    }
}
host_fn! {
    fn RegOpenKeyExA[ctx](root: u64, sub: u64, options: u32, access: u32, out: *mut u64) -> u32 {
        open(root, sub, out, false, std::ptr::null_mut()).unwrap_or_else(|| {
            call!(
                ctx,
                "advapi32.dll",
                "RegOpenKeyExA",
                &[root, sub, options.into(), access.into(), out as u64],
            ) as u32
        })
    }
}
host_fn! {
    fn RegCloseKey[ctx](h: u64) -> u32 {
        if KEYS.lock().unwrap().handles.remove(&h).is_some() {
            return 0;
        }
        call!(ctx, "advapi32.dll", "RegCloseKey", &[h]) as u32
    }
}
host_fn! {
    fn RegSetValueExA(h: u64, name: u64, res: u32, kind: u32, data: *const u8, n: u32) -> u32 {
        if res != 0 || n > 16 << 20 || (n != 0 && data.is_null()) {
            return 87;
        }
        let mut keys = KEYS.lock().unwrap();
        let Some(path) = path(&keys, h, 0) else {
            return 6;
        };
        let data = if n == 0 {
            vec![]
        } else {
            unsafe { std::slice::from_raw_parts(data, n as usize) }.to_vec()
        };
        keys.keys
            .entry(path)
            .or_default()
            .insert(string(name), Some((kind, data)));
        0
    }
}
host_fn! {
    fn RegDeleteValueA(h: u64, name: u64) -> u32 {
        let mut keys = KEYS.lock().unwrap();
        let Some(path) = path(&keys, h, 0) else {
            return 6;
        };
        let old = keys
            .keys
            .entry(path)
            .or_default()
            .insert(string(name), None);
        if old.flatten().is_some() { 0 } else { 2 }
    }
}
#[derive(Clone, Copy)]
struct ResultBuffer {
    kind: *mut u32,
    data: *mut u8,
    bytes: *mut u32,
}
fn read(ctx: *mut GuestCtx, root: u64, sub: u64, name: u64, flags: u32, out: ResultBuffer) -> u32 {
    let ResultBuffer { kind, data, bytes } = out;
    if !data.is_null() && bytes.is_null() {
        return 87;
    }
    let found = {
        let keys = KEYS.lock().unwrap();
        path(&keys, root, sub).and_then(|p| keys.keys.get(&p)?.get(&string(name)).cloned())
    };
    let (ty, mut value) = match found {
        Some(Some(item)) => item,
        Some(None) => return 2,
        None => {
            let mut h = root;
            macro_rules! adv {
                ($n:literal, $args:expr $(,)?) => {
                    call!(ctx, "advapi32.dll", $n, $args) as u32
                };
            }
            if sub != 0 {
                let e = adv!("RegOpenKeyExA", &[root, sub, 0, 1, &raw mut h as u64]);
                if e != 0 {
                    return e;
                }
            }
            let mut t = 0u32;
            let mut n = 0u32;
            let mut e = adv!(
                "RegQueryValueExA",
                &[h, name, 0, &raw mut t as u64, 0, &raw mut n as u64],
            );
            if n > 16 << 20 {
                e = 8
            }
            let mut b = vec![];
            if e == 0 {
                b.resize(n as usize, 0);
                e = adv!(
                    "RegQueryValueExA",
                    &[
                        h,
                        name,
                        0,
                        &raw mut t as u64,
                        b.as_mut_ptr() as u64,
                        &raw mut n as u64,
                    ],
                );
            }
            if sub != 0 {
                adv!("RegCloseKey", &[h]);
            }
            if e != 0 {
                return e;
            }
            (t, b)
        }
    };
    let mask = match ty {
        0..=4 => 1 << ty,
        7 => 32,
        11 => 64,
        _ => 0,
    };
    if flags & 65535 != 0 && flags & 65535 != 65535 && flags & mask == 0 {
        return 1630;
    }
    if flags != 0 && matches!(ty, 1 | 2 | 7) && value.last() != Some(&0) {
        value.push(0)
    }
    unsafe {
        if !kind.is_null() {
            kind.write_unaligned(ty)
        }
        if !bytes.is_null() {
            let cap = if data.is_null() {
                0
            } else {
                bytes.read_unaligned()
            };
            bytes.write_unaligned(value.len() as u32);
            if !data.is_null() {
                if (cap as usize) < value.len() {
                    return 234;
                }
                data.copy_from_nonoverlapping(value.as_ptr(), value.len());
            }
        }
    }
    0
}
host_fn! {
    fn RegQueryValueExA[ctx](
        h: u64,
        name: u64,
        _reserved: u64,
        kind: *mut u32,
        data: *mut u8,
        bytes: *mut u32,
    ) -> u32 {
        if !KEYS.lock().unwrap().handles.contains_key(&h) {
            return call!(
                ctx,
                "advapi32.dll",
                "RegQueryValueExA",
                &[h, name, 0, kind as u64, data as u64, bytes as u64],
            ) as u32;
        }
        read(ctx, h, 0, name, 0, ResultBuffer { kind, data, bytes })
    }
}
host_fn! {
    fn RegGetValueA[ctx](
        h: u64,
        sub: u64,
        name: u64,
        flags: u32,
        kind: *mut u32,
        data: *mut u8,
        bytes: *mut u32,
    ) -> u32 {
        let clear = if flags & 0x20000000 != 0 && !bytes.is_null() && !data.is_null() {
            unsafe { bytes.read_unaligned() }
        } else {
            0
        };
        let e = read(ctx, h, sub, name, flags, ResultBuffer { kind, data, bytes });
        if e != 0 && clear != 0 {
            unsafe { data.write_bytes(0, clear as usize) }
        }
        e
    }
}
pub const WRITE: &[HostFunction] =
    host_table! {"advapi32.dll":RegCreateKeyExA,RegSetValueExA,RegDeleteValueA,RegGetValueA};
pub const SCOPED: &[HostFunction] =
    host_table! {"advapi32.dll":RegOpenKeyExA,RegCloseKey,RegQueryValueExA};
#[test]
fn private_registry() {
    use hn_abi::{Win32Host, call_guest};
    let host = crate::host::Host(&hn_win32::Windows);
    crate::imports::provide();
    let mut stack = [0u64; 256];
    let mut ctx = GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut invoke = |name: &str, args: &[u64]| {
        let f = host.function("advapi32.dll", name).unwrap();
        unsafe { call_guest(&raw mut ctx, f.call, args) }
    };
    let mut h = 0u64;
    let path = c"Software\\H2UnitTest".as_ptr() as u64;
    let name = c"Example".as_ptr() as u64;
    assert_eq!(
        invoke(
            "RegCreateKeyExA",
            &[0x80000001, path, 0, 0, 0, 0, 0, &raw mut h as u64, 0]
        ),
        0
    );
    assert_eq!(
        invoke(
            "RegSetValueExA",
            &[h, name, 0, 4, &42u32 as *const _ as u64, 4]
        ),
        0
    );
    let mut result = 0u32;
    let mut len = 4u32;
    assert_eq!(
        invoke(
            "RegGetValueA",
            &[
                h,
                0,
                name,
                16,
                0,
                &raw mut result as u64,
                &raw mut len as u64
            ]
        ),
        0
    );
    assert_eq!(result, 42);
    assert_eq!(invoke("RegDeleteValueA", &[h, name]), 0);
    assert_eq!(invoke("RegCloseKey", &[h]), 0);
}
