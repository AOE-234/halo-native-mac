//! Halo 2 looks for audio render endpoints in the Windows PnP tree
//! (2c4fce). This host has no Windows PnP devices. Miles gets a real
//! Core Audio device through waveOut instead. Keep information sets
//! separate from kernel handles and report ERROR_NO_MORE_ITEMS.
use crate::imports::{call, k};
use hn_abi::{HostFunction, HostResult, host_fn, host_table, loud_stop};
use hn_win32::sound_devices;
use std::{
    collections::BTreeSet,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
static SETS: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
static NEXT: AtomicU64 = AtomicU64::new(0x4842_504e_5000);
const AUDIO: [u32; 4] = [0xe6327cad, 0x4949dcec, 0x1e998aae, 0xd2796a97];
host_fn! {
    fn SetupDiGetClassDevsA[ctx](class: *const [u32; 4], filter: u64, _parent: u64, flags: u32) -> u64 {
        if class.is_null() {
            k!(ctx, "SetLastError", &[87]);
            return u64::MAX;
        }
        if unsafe { class.read_unaligned() } != AUDIO || flags != 0x12 || filter != 0 {
            loud_stop("Halo 2 SetupDiGetClassDevsA: unexpected device class")
        }
        let h = NEXT.fetch_add(1, Ordering::Relaxed);
        SETS.lock().unwrap().insert(h);
        h
    }
}
host_fn! {
    fn SetupDiEnumDeviceInterfaces[ctx](
        set: u64,
        device: u64,
        class: *const [u32; 4],
        _index: u32,
        out: *const u32,
    ) -> u32 {
        let error = if !SETS.lock().unwrap().contains(&set) {
            6
        } else if device != 0
            || class.is_null()
            || out.is_null()
            || unsafe { class.read_unaligned() } != AUDIO
            || unsafe { out.read_unaligned() } != 32
        {
            87
        } else {
            259
        };
        k!(ctx, "SetLastError", &[error]);
        0
    }
}
host_fn! {
    fn SetupDiDestroyDeviceInfoList[ctx](set: u64) -> u32 {
        if SETS.lock().unwrap().remove(&set) {
            return 1;
        }
        k!(ctx, "SetLastError", &[6]);
        0
    }
}
pub const FUNCTIONS: &[HostFunction] = host_table! {"setupapi.dll":SetupDiGetClassDevsA,SetupDiEnumDeviceInterfaces,SetupDiDestroyDeviceInfoList,SetupDiGetDeviceInterfaceDetailW,SetupDiGetDeviceInstanceIdW};
#[test]
fn audio_class_lifetime() {
    crate::imports::provide();
    let mut stack = [0u64; 256];
    let mut ctx = hn_abi::GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let mut run =
        |name: &str, args: &[u64]| crate::imports::named(&raw mut ctx, "setupapi.dll", name, args);
    let class = AUDIO;
    let p = class.as_ptr() as u64;
    let set = run("SetupDiGetClassDevsA", &[p, 0, 0, 0x12]);
    let output = [32u32; 8];
    assert_eq!(
        run(
            "SetupDiEnumDeviceInterfaces",
            &[set, 0, p, 0, output.as_ptr() as u64]
        ),
        0
    );
    assert_eq!(run("SetupDiDestroyDeviceInfoList", &[set]), 1);
    assert_eq!(k!(&raw mut ctx, "GetLastError", &[]), 259);
}

// No member can be returned from the empty audio-device set. Distinguish
// a stale set from a caller-supplied device that was never enumerated.
macro_rules! detail {
    ($name:ident) => {
        host_fn! {fn $name[ctx](set:u64)->u32{
            let valid=SETS.lock().unwrap().contains(&set);
            k!(ctx,"SetLastError",&[if valid {87} else {6}]);
            0
        }}
    };
}
detail!(SetupDiGetDeviceInstanceIdW);
detail!(SetupDiGetDeviceInterfaceDetailW);

// The game has no console. As with GetConsoleMode, redirected file handles
// are valid for ReadFile/WriteFile only. Never touch the Mac's terminal.
macro_rules! console {
    ($name:ident) => {
        host_fn! {fn $name[ctx](_h:u64,_data:u64,_n:u32,done:*mut u32)->u32{
            if !done.is_null(){ unsafe{done.write_unaligned(0)} }
            k!(ctx,"SetLastError",&[6]);
            0
        }}
    };
}
console!(ReadConsoleW);
console!(WriteConsoleA);
console!(WriteConsoleW);
host_fn! {
    fn SetThreadExecutionState[ctx](flags:u32)->u32 {
        // The OS owns sleep policy. The two optional hints at 2ebd6b and
        // 2ec1b8 must not change it or report a power assertion we don't hold.
        k!(ctx,"SetLastError",&[if matches!(flags,0x80000003|0x80000000){50}else{87}]);
        0
    }
}
pub const KERNEL: &[HostFunction] =
    host_table! {"kernel32.dll":ReadConsoleW,WriteConsoleA,WriteConsoleW,SetThreadExecutionState};

// No shell is offered to the guest. Explicitly deny launching a program,
// document handler or URL, including the error-report path.
macro_rules! deny_launch {
    ($name:ident) => {
        host_fn! {fn $name[ctx]()->u64{
            k!(ctx,"SetLastError",&[5]);
            5 // SE_ERR_ACCESSDENIED
        }}
    };
}
deny_launch!(ShellExecuteA);
deny_launch!(ShellExecuteW);
pub const SHELL: &[HostFunction] = host_table! {"shell32.dll":ShellExecuteA,ShellExecuteW};

// These are the three original in-process class requests. There is no
// WMI or text-services framework. The guest tests for failed activation
// before using the optional interfaces. The endpoint manager lists one
// device (hn_win32::sound_devices), or the engine never starts Miles
// (6cb151). It is made here and not by ole32, which wants CoInitialize
// first: the engine starts its sound anew after CoUninitialize (6ca722).
// Leave all other requests with the supplied host.
/// The endpoint only has to be there. Halo 2 never activates it.
pub(crate) fn one_sound_device() -> HostResult<()> {
    sound_devices::one_sound_device(|_, _, _| sound_devices::NO_INTERFACE)
}
host_fn! {
    fn CoCreateInstance[ctx](class:*const [u32;4],outer:u64,kind:u32,iid:*const u128,out:*mut u64)->u32{
        if out.is_null() {return 0x80004003}
        if class.is_null() {return 0x80070057}
        let id=unsafe{class.read_unaligned()};
        if id == [0xbcde0395,0x467ce52f,0x57c43d8e,0x2e699192] {
            // SAFETY: the engine's own arguments, in its turn.
            return unsafe{
                out.write_unaligned(0);
                sound_devices::enumerator(ctx,iid,out)
            };
        }
        if matches!(id,
            [0x4590f811,0x11d01d3a,0xaa001f89,0x242e4b00] |
            [0x4df0c730,0x4ae3df9d,0x6baa5391,0x5a79e982]) {
            unsafe{out.write_unaligned(0)};
            return 0x80040154;
        }
        call!(ctx,"ole32.dll","CoCreateInstance",&[class as u64,outer,kind.into(),iid as u64,out as u64]) as u32
    }
}
pub const SCOPED: &[HostFunction] = host_table! {"ole32.dll":CoCreateInstance};

#[test]
fn private_devices_and_shell() {
    use hn_abi::Win32Host;
    crate::imports::provide();
    let mut stack = [0u64; 256];
    let mut ctx = hn_abi::GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let host = crate::host::Host(&hn_win32::Windows);
    let mut run = |dll, name, args: &[u64]| {
        let f = host.function(dll, name).unwrap();
        unsafe { hn_abi::call_guest(&raw mut ctx, f.call, args) }
    };
    for name in ["WriteConsoleA", "WriteConsoleW", "ReadConsoleW"] {
        let mut n = 7u32;
        assert_eq!(
            run("kernel32.dll", name, &[0, 0, 5, &raw mut n as u64, 0]),
            0
        );
        assert_eq!(n, 0);
        assert_eq!(run("kernel32.dll", "GetLastError", &[]), 6);
    }
    // WMI, which is not here.
    let cls = [0x4590f811u32, 0x11d01d3a, 0xaa001f89, 0x242e4b00];
    let mut out = 123u64;
    assert_eq!(
        run(
            "ole32.dll",
            "CoCreateInstance",
            &[cls.as_ptr() as u64, 0, 1, 0, &raw mut out as u64]
        ) as u32,
        0x80040154
    );
    assert_eq!(out, 0);
    assert_eq!(run("shell32.dll", "ShellExecuteW", &[]), 5);
    assert_eq!(run("kernel32.dll", "GetLastError", &[]), 5);
}

/// The engine's way to its sound (6cb151, 6caef0, 6cb3b8 and 6ca6d4), without CoInitialize, as when it starts anew.
#[test]
fn the_engine_finds_a_sound_device_without_a_number() {
    use hn_abi::{Win32Host, hooks::call_guest_at};
    one_sound_device().unwrap();
    let mut stack = [0u64; 256];
    let mut ctx = hn_abi::GuestCtx::new();
    ctx.rsp = stack.as_mut_ptr().wrapping_add(stack.len()) as u64;
    let ctx = &raw mut ctx;
    let host = crate::host::Host(&hn_win32::Windows);
    let create = host.function("ole32.dll", "CoCreateInstance").unwrap();
    let class = [0xbcde0395u32, 0x467ce52f, 0x57c43d8e, 0x2e699192];
    let iid = [0xa95664d2u32, 0x4f359614, 0x8dde46a7, 0xe61736b6];
    let mut out = [0u64; 3];
    let place = out.as_mut_ptr();
    let read = |n: usize| unsafe { place.add(n).read() };
    let args = [
        class.as_ptr() as u64,
        0,
        1,
        iid.as_ptr() as u64,
        place as u64,
    ];
    assert_eq!(unsafe { hn_abi::call_guest(ctx, create.call, &args) }, 0);
    let method = |object: u64, slot: usize, args: &[u64]| unsafe {
        let target = (object as *const *const u64).read().add(slot).read();
        call_guest_at(ctx, target, &[&[object], args, &[place as u64]].concat()) as u32
    };
    let list = read(0);
    assert_eq!(method(list, 4, &[0, 0]), 0, "the standard device");
    let device = read(0);
    assert_eq!((method(device, 6, &[]), read(0) as u32), (0, 1), "active");
    assert_eq!(method(device, 4, &[0]), 0, "what is known of it");
    let store = read(0);
    // Its number: with it Miles would try DirectSound only.
    let key = [0x1da5d803u32, 0x4eddd492, 0xc0e0238c, 0x0e7feeff, 4];
    unsafe { place.write_bytes(9, 3) };
    assert_eq!(method(store, 5, &[key.as_ptr() as u64]), 0x80070490);
    assert_eq!((read(0), read(1), read(2)), (0, 0, 0));
}
