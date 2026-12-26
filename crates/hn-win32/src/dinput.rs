//! `DINPUT8.dll` on a machine without DirectInput devices.
//!
//! The object is real, because an engine that does not get one may give up on XInput as well: it asks for both in one
//! function. Controllers, keyboard and mouse come from hn-input.
use crate::{asked_by, memory};
use hn_abi::{HostFunction, ImageLoader, host_fn, host_table, loud_stop};
use hn_image::Loader;

const OK: u32 = 0;
const NO_INTERFACE: u32 = 0x8000_4002;
const POINTER: u32 = 0x8000_4003;
const NO_AGGREGATION: u32 = 0x8004_0110;
/// `DIERR_DEVICENOTREG`.
const NO_SUCH_DEVICE: u32 = 0x8004_0154;
const OUT_OF_MEMORY: u32 = 0x8007_000E;
const INVALID_ARGUMENT: u32 = 0x8007_0057;
/// `DIERR_OLDDIRECTINPUTVERSION` and `DIERR_BETADIRECTINPUTVERSION`.
const OLD_VERSION: u32 = 0x8007_047E;
const NEW_VERSION: u32 = 0x8007_0481;

/// As it lies in memory: 32, 16 and 16 bits, then 8 bytes.
pub const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> u128 {
    a as u128 | (b as u128) << 32 | (c as u128) << 48 | (u64::from_le_bytes(d) as u128) << 64
}
/// `IUnknown`.
pub const UNKNOWN: u128 = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const TAIL: [u8; 8] = [0xaa, 0x99, 0x5d, 0x64, 0xed, 0x36, 0x97, 0x00];
/// `IDirectInput8A` and `IDirectInput8W`. The two differ only in the texts about devices, and there are none.
const DIRECT_INPUT: [u128; 2] = [
    guid(0xbf79_8030, 0x483a, 0x4da2, TAIL),
    guid(0xbf79_8031, 0x483a, 0x4da2, TAIL),
];

/// The object in game memory.
#[repr(C)]
struct Object {
    table: u64,
    owners: u32,
    methods: [u64; METHODS.len()],
}

/// # Safety
/// `this` is a live object of ours, and the thread has the turn.
unsafe fn owners(this: *mut Object, change: i32) -> u32 {
    // SAFETY: the caller's promise.
    unsafe {
        let count = (*this).owners.wrapping_add_signed(change);
        (*this).owners = count;
        count
    }
}

host_fn! {
    fn query_interface(this: *mut Object, iid: *const u128, out: *mut u64) -> u32 {
        if iid.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's id and variable, and our object.
        unsafe {
            let iid = iid.read_unaligned();
            if iid != UNKNOWN && !DIRECT_INPUT.contains(&iid) {
                out.write_unaligned(0);
                return NO_INTERFACE;
            }
            owners(this, 1);
            out.write_unaligned(this as u64);
        }
        OK
    }
}
host_fn! {
    fn add_ref(this: *mut Object) -> u32 {
        // SAFETY: our object.
        unsafe { owners(this, 1) }
    }
}
host_fn! {
    fn release(this: *mut Object) -> u32 {
        // SAFETY: our object.
        let left = unsafe { owners(this, -1) };
        if left == 0 && !memory::free(this as u64) {
            loud_stop("IDirectInput8::Release of something else");
        }
        left
    }
}
host_fn! {
    fn create_device(_this: u64, device: *const u128, out: *mut u64, _outer: u64) -> u32 {
        if device.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(0) };
        NO_SUCH_DEVICE
    }
}
host_fn! {
    /// There are none, so the game's function is never called.
    fn enum_devices(_this: u64, _kind: u32, see: u64, _context: u64, _flags: u32) -> u32 {
        if see == 0 { INVALID_ARGUMENT } else { OK }
    }
}
host_fn! {
    fn device_status(_this: u64, device: *const u128) -> u32 {
        const NOT_ATTACHED: u32 = 1;
        if device.is_null() { POINTER } else { NOT_ATTACHED }
    }
}
host_fn! { fn control_panel(_this: u64, _window: u64, _flags: u32) -> u32 { OK } }
host_fn! { fn initialize(_this: u64, _instance: u64, version: u32) -> u32 { check(version) } }
host_fn! {
    fn find_device(_this: u64, _class: u64, _name: u64, out: *mut u128) -> u32 {
        if out.is_null() { POINTER } else { NO_SUCH_DEVICE }
    }
}
host_fn! {
    fn enum_by_semantics(_this: u64, _user: u64, _actions: u64, see: u64, _context: u64, _flags: u32) -> u32 {
        if see == 0 { INVALID_ARGUMENT } else { OK }
    }
}

macro_rules! methods {
    ($($name:literal => $call:ident),* $(,)?) => {
        [$(HostFunction {
            dll: "DINPUT8.dll",
            name: concat!("IDirectInput8::", $name),
            call: $call,
            finished: true,
        }),*]
    };
}
/// In the order of Microsoft's `dinput.h`.
const METHODS: [HostFunction; 11] = methods! {
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "CreateDevice" => create_device, "EnumDevices" => enum_devices, "GetDeviceStatus" => device_status,
    "RunControlPanel" => control_panel, "Initialize" => initialize, "FindDevice" => find_device,
    "EnumDevicesBySemantics" => enum_by_semantics, "ConfigureDevices" => configure,
};
host_fn! {
    /// Windows shows a window to change which button does what. No device, nothing to show.
    fn configure(_this: u64, _callback: u64, _settings: u64, _flags: u32, _context: u64) -> u32 { OK }
}

fn check(version: u32) -> u32 {
    match version {
        0x800 => OK,
        0..0x800 => OLD_VERSION,
        _ => NEW_VERSION,
    }
}

host_fn! {
    fn DirectInput8Create[ctx](_instance: u64, version: u32, iid: *const u128, out: *mut u64, outer: u64) -> u32 {
        if iid.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's id and variable.
        let iid = unsafe {
            out.write_unaligned(0);
            iid.read_unaligned()
        };
        if outer != 0 {
            return NO_AGGREGATION;
        }
        if iid != UNKNOWN && !DIRECT_INPUT.contains(&iid) {
            return NO_INTERFACE;
        }
        let checked = check(version);
        if checked != OK {
            return checked;
        }
        let Some(at) = memory::allocate(size_of::<Object>() as u64, 16, false, 0, asked_by(ctx)) else {
            return OUT_OF_MEMORY;
        };
        let object = Object {
            table: at + std::mem::offset_of!(Object, methods) as u64,
            owners: 1,
            methods: METHODS.each_ref().map(|method| Loader.address_of(method)),
        };
        // SAFETY: a new game block of this size, and the game's variable.
        unsafe {
            (at as *mut Object).write(object);
            out.write_unaligned(at);
        }
        OK
    }
}

pub static DINPUT8: &[HostFunction] = host_table! { "DINPUT8.dll": DirectInput8Create };
