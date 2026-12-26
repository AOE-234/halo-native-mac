//! Windows' list of sound devices (`MMDeviceEnumerator`), which has none.
//!
//! The engines hold FMOD, and only to unpack sound files: they never ask it to play. It still looks for a device when it
//! starts. With an empty list it takes its own silent output, as on a PC without a sound card. What is heard goes
//! through XAudio2 (hn-audio).
use crate::{
    asked_by,
    dinput::{UNKNOWN, guid},
    memory,
};
use hn_abi::{GuestCtx, HostFunction, ImageLoader, host_fn, loud_stop};
use hn_image::Loader;

const OK: u32 = 0;
const NO_INTERFACE: u32 = 0x8000_4002;
const POINTER: u32 = 0x8000_4003;
const INVALID_ARGUMENT: u32 = 0x8007_0057;
/// `E_NOTFOUND`: there is no such device.
const NOT_FOUND: u32 = 0x8007_0490;
const OUT_OF_MEMORY: u32 = 0x8007_000E;

const ENUMERATOR: u128 = guid(
    0xa956_64d2,
    0x9614,
    0x4f35,
    [0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6],
);
const COLLECTION: u128 = guid(
    0x0bd7_a1be,
    0x7a1a,
    0x44db,
    [0x83, 0x97, 0xcc, 0x53, 0x92, 0x38, 0x7b, 0x5e],
);

/// The object in game memory.
#[repr(C)]
struct Object {
    table: u64,
    owners: u32,
    id: u128,
}

host_fn! {
    fn query_interface(this: *mut Object, iid: *const u128, out: *mut u64) -> u32 {
        if iid.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's id and variable, and our object.
        unsafe {
            let iid = iid.read_unaligned();
            if iid != UNKNOWN && iid != (*this).id {
                out.write_unaligned(0);
                return NO_INTERFACE;
            }
            (*this).owners += 1;
            out.write_unaligned(this as u64);
        }
        OK
    }
}
host_fn! {
    fn add_ref(this: *mut Object) -> u32 {
        // SAFETY: our object.
        unsafe {
            (*this).owners += 1;
            (*this).owners
        }
    }
}
host_fn! {
    fn release(this: *mut Object) -> u32 {
        // SAFETY: our object.
        let left = unsafe {
            (*this).owners = (*this).owners.wrapping_sub(1);
            (*this).owners
        };
        if left == 0 && !memory::free(this as u64) {
            loud_stop("Release of a sound device list that is not ours");
        }
        left
    }
}
host_fn! {
    fn enum_endpoints[ctx](_this: u64, _flow: u32, _states: u32, out: *mut u64) -> u32 {
        // SAFETY: the game's variable.
        unsafe { create(ctx, COLLECTION, &LIST, out) }
    }
}
host_fn! {
    fn no_device(_this: u64, _a: u64, _b: u64, out: *mut u64) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(0) };
        NOT_FOUND
    }
}
host_fn! {
    fn get_device(_this: u64, _id: u64, out: *mut u64) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(0) };
        NOT_FOUND
    }
}
host_fn! {
    /// Nothing ever changes in an empty list, so the game's object is never called.
    fn listen(_this: u64, listener: u64) -> u32 { if listener == 0 { POINTER } else { OK } }
}
host_fn! {
    fn count(_this: u64, out: *mut u32) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(0) };
        OK
    }
}
host_fn! {
    fn item(_this: u64, _n: u32, out: *mut u64) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(0) };
        INVALID_ARGUMENT
    }
}

macro_rules! methods {
    ($of:literal: $($name:literal => $call:ident),* $(,)?) => {
        [$(HostFunction {
            dll: "MMDevAPI.dll",
            name: concat!($of, "::", $name),
            call: $call,
            finished: true,
        }),*]
    };
}
// In the order of Microsoft's `mmdeviceapi.h`.
static DEVICES: [HostFunction; 8] = methods! { "IMMDeviceEnumerator":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "EnumAudioEndpoints" => enum_endpoints, "GetDefaultAudioEndpoint" => no_device, "GetDevice" => get_device,
    "RegisterEndpointNotificationCallback" => listen, "UnregisterEndpointNotificationCallback" => listen,
};
static LIST: [HostFunction; 5] = methods! { "IMMDeviceCollection":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "GetCount" => count, "Item" => item,
};

/// # Safety
/// `out` is null or the game's variable, and the thread has the turn.
unsafe fn create(ctx: *mut GuestCtx, id: u128, methods: &[HostFunction], out: *mut u64) -> u32 {
    if out.is_null() {
        return POINTER;
    }
    let head = size_of::<Object>();
    let size = (head + 8 * methods.len()) as u64;
    let Some(at) = memory::allocate(size, 16, false, 0, asked_by(ctx)) else {
        return OUT_OF_MEMORY;
    };
    let table = at + head as u64;
    // SAFETY: a new game block of this size, and the game's variable.
    unsafe {
        for (n, method) in methods.iter().enumerate() {
            (table as *mut u64).add(n).write(Loader.address_of(method));
        }
        (at as *mut Object).write(Object {
            table,
            owners: 1,
            id,
        });
        out.write_unaligned(at);
    }
    OK
}

/// `CoCreateInstance` for this class, from `c/ole.c`.
///
/// # Safety
/// The game's arguments, on a thread that has the turn.
#[unsafe(no_mangle)]
unsafe extern "C" fn hn_w32_sound_devices(
    ctx: *mut GuestCtx,
    iid: *const u128,
    out: *mut u64,
) -> u32 {
    // SAFETY: the caller's promise.
    unsafe {
        if iid.is_null() {
            return POINTER;
        }
        match iid.read_unaligned() {
            UNKNOWN | ENUMERATOR => create(ctx, ENUMERATOR, &DEVICES, out),
            _ => NO_INTERFACE,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_as_they_lie_in_memory() {
        // a95664d2-9614-4f35-a746-de8db63617e6
        let start = super::ENUMERATOR.to_le_bytes();
        assert_eq!(
            start[..9],
            [0xd2, 0x64, 0x56, 0xa9, 0x14, 0x96, 0x35, 0x4f, 0xa7]
        );
    }
}
