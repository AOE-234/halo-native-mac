//! Only imports bound into these four images should see Halo 2 as the
//! default module. Keep shared Windows, Bink and other titles unchanged.
use crate::imports::k;
use hn_abi::{
    HostFunction, HostResult, Win32Host, host_fn, host_table,
    memory::{LiveAllocation, MemoryRange, Protection},
    services::InFront,
};
pub(crate) struct Host<'a>(pub &'a dyn Win32Host);
const ENGINE_BASE: u64 = crate::FILES[0].base;
include!("../../hn-h1/src/default_module.rs");
impl Win32Host for Host<'_> {
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction> {
        MODULE
            .iter()
            .chain(crate::registry::SCOPED)
            .chain(crate::sync::SCOPED)
            .chain(crate::texture::SCOPED)
            .chain(crate::loading::SCOPED)
            .chain(crate::window::SCOPED)
            .chain(crate::devices::SCOPED)
            .chain(READ)
            .chain(LIBRARY)
            .find(|f| f.dll.eq_ignore_ascii_case(dll) && f.name == name)
            .copied()
            .or_else(|| self.0.function(dll, name))
    }
    fn in_front_of(&self, dll: &str, name: &str) -> Option<InFront> {
        crate::miles::DOOR
            .iter()
            .find(|f| f.dll.eq_ignore_ascii_case(dll) && f.name == name)
            .map(|&f| InFront::Ours(f))
    }
    fn allocate(
        &self,
        at: Option<u64>,
        size: u64,
        protection: Protection,
    ) -> HostResult<MemoryRange> {
        self.0.allocate(at, size, protection)
    }
    fn free(&self, address: u64) -> HostResult<()> {
        self.0.free(address)
    }
    fn protect(&self, r: MemoryRange, p: Protection) -> HostResult<()> {
        self.0.protect(r, p)
    }
    fn live_allocations(&self, see: &mut dyn FnMut(LiveAllocation)) {
        self.0.live_allocations(see)
    }
}
// Havok's stack tracer (MOPP +10380) and the engine's crash writer take the
// debugging library's functions by name if there is one. There is none.
host_fn! {
    fn LoadLibraryA[ctx](name: *const i8) -> u64 {
        // SAFETY: null or the engine's string.
        let debugging = !name.is_null() && unsafe { CStr::from_ptr(name) }
            .to_bytes()
            .rsplit(|b| matches!(b, b'\\' | b'/'))
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case(b"dbghelp.dll") || n.eq_ignore_ascii_case(b"dbghelp"));
        if debugging {
            k!(ctx, "SetLastError", &[126]);
            return 0;
        }
        k!(ctx, "LoadLibraryA", &[name as u64])
    }
}
const LIBRARY: &[HostFunction] = host_table! {"kernel32.dll":LoadLibraryA};
#[test]
fn no_debugging_library() {
    let f = Host(&hn_win32::Windows)
        .function("KERNEL32.dll", "LoadLibraryA")
        .unwrap();
    let mut stack = [0u64; 256];
    let mut ctx = hn_abi::GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    for name in [c"DbgHelp.dll", c"C:\\Windows\\dbghelp.dll"] {
        let name = [name.as_ptr() as u64];
        assert_eq!(
            unsafe { hn_abi::call_guest(&raw mut ctx, f.call, &name) },
            0
        );
    }
}
#[test]
fn isolated_module() {
    let host = Host(&hn_win32::Windows);
    let mut ctx = hn_abi::GuestCtx::new();
    let mut stack = [0u64; 128];
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    for w in [&host as &dyn Win32Host, &hn_win32::Windows] {
        let f = w.function("KERNEL32.dll", "GetModuleHandleA").unwrap();
        let answer = unsafe { hn_abi::call_guest(&raw mut ctx, f.call, &[0]) };
        assert_eq!(
            answer,
            hn_abi::memory::image_base(if std::ptr::eq(w, &host as &dyn Win32Host) {
                10
            } else {
                0
            })
        );
    }
}

// The companions' CRTs can redirect guest standard handles and modify
// their environment. Neither operation may reach process-wide Mac state.
use std::{collections::BTreeMap, ffi::CStr, sync::Mutex};
static STD: Mutex<BTreeMap<u32, u64>> = Mutex::new(BTreeMap::new());
static VARS: Mutex<BTreeMap<Vec<u8>, Option<Vec<u8>>>> = Mutex::new(BTreeMap::new());
host_fn! {
    fn SetStdHandle[ctx](id: u32, h: u64) -> u32 {
        if !(0xfffffff4..=0xfffffff6).contains(&id) {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        }
        STD.lock().unwrap().insert(id, h);
        1
    }
}
host_fn! {
    fn GetStdHandle[ctx](id: u32) -> u64 {
        let saved = STD.lock().unwrap().get(&id).copied();
        saved.unwrap_or_else(|| k!(ctx, "GetStdHandle", &[id.into()]))
    }
}
fn variable(p: *const i8) -> Option<Vec<u8>> {
    if p.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(p) }.to_bytes();
    if name.is_empty() || name.contains(&b'=') {
        return None;
    }
    Some(name.to_ascii_lowercase())
}
host_fn! {
    fn SetEnvironmentVariableA[ctx](name: *const i8, value: *const i8) -> u32 {
        let Some(key) = variable(name) else {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        };
        let value = if value.is_null() {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(value) }
                    .to_bytes_with_nul()
                    .to_owned(),
            )
        };
        VARS.lock().unwrap().insert(key, value);
        1
    }
}
host_fn! {
    fn GetEnvironmentVariableA[ctx](name: *const i8, out: *mut u8, n: u32) -> u32 {
        let Some(key) = variable(name) else {
            k!(ctx, "SetLastError", &[87]);
            return 0;
        };
        let result = VARS.lock().unwrap().get(&key).cloned();
        match result {
            None => k!(
                ctx,
                "GetEnvironmentVariableA",
                &[name as u64, out as u64, n.into()],
            ) as u32,
            Some(None) => {
                k!(ctx, "SetLastError", &[203]);
                0
            }
            Some(Some(s)) => {
                if out.is_null() || s.len() > n as usize {
                    return s.len() as u32;
                }
                unsafe { out.copy_from_nonoverlapping(s.as_ptr(), s.len()) };
                s.len() as u32 - 1
            }
        }
    }
}
pub const ENV: &[HostFunction] = host_table! {"kernel32.dll":SetEnvironmentVariableA,SetStdHandle};
const READ: &[HostFunction] = host_table! {"kernel32.dll":GetEnvironmentVariableA,GetStdHandle};
#[test]
fn private_environment() {
    crate::imports::provide();
    let host = Host(&hn_win32::Windows);
    let mut stack = [0u64; 256];
    let mut ctx = hn_abi::GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut run = |n: &str, a: &[u64]| {
        let f = host.function("kernel32.dll", n).unwrap();
        unsafe { hn_abi::call_guest(&raw mut ctx, f.call, a) }
    };
    let key = c"H2_TEST_ENV".as_ptr() as u64;
    let mut buf = [0u8; 5];
    assert_eq!(
        run("SetEnvironmentVariableA", &[key, c"test".as_ptr() as u64]),
        1
    );
    assert_eq!(run("GetEnvironmentVariableA", &[key, 0, 0]), 5);
    assert_eq!(
        run(
            "GetEnvironmentVariableA",
            &[key, buf.as_mut_ptr() as u64, 5]
        ),
        4
    );
    assert_eq!(&buf, b"test\0");
    assert_eq!(run("SetEnvironmentVariableA", &[key, 0]), 1);
}
