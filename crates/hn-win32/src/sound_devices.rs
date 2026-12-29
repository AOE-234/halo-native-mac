//! Windows' list of sound devices (`MMDeviceEnumerator`). It is empty, unless a game's crate asks for one device.
//!
//! Five engines hold FMOD only to unpack sound files: they never ask it to play. It still looks for a device when it
//! starts, and must go on finding none. What is heard of them goes through XAudio2 (hn-audio).
//!
//! Halo CE and Halo 2 play through this list, so each calls [`one_sound_device`] before its images are loaded. Halo CE's
//! FMOD opens the device itself (`IMMDevice::Activate`). Halo 2 only wants to see that there is one, and its Miles then
//! takes `waveOut`: that needs the *number* of the device to be refused, see `get_value`.
use crate::{asked_by, dinput::UNKNOWN, memory};
use hn_abi::{GuestCtx, HostError, HostFunction, HostResult, ImageLoader, host_fn, loud_stop};
use hn_image::Loader;
use std::sync::OnceLock;

pub use crate::dinput::guid;

const OK: u32 = 0;
pub const NO_INTERFACE: u32 = 0x8000_4002;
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

const DEVICE: u128 = guid(
    0xd666_063f,
    0x1587,
    0x4e43,
    [0x81, 0xf1, 0xb9, 0x48, 0xe8, 0x07, 0x36, 0x3f],
);
const STORE: u128 = guid(
    0x886d_8eeb,
    0x8cf2,
    0x4446,
    [0x8d, 0x02, 0xcd, 0xba, 0x1d, 0xbd, 0xcf, 0x99],
);
/// `PKEY_Device_FriendlyName` and `PKEY_DeviceInterface_FriendlyName`. Both have the number 2.
const NAMES: [(u128, &str); 2] = [
    (
        guid(
            0xa45c_254e,
            0xdf1c,
            0x4efd,
            [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
        ),
        "Mac",
    ),
    (
        guid(
            0x026e_516e,
            0xb814,
            0x414b,
            [0x83, 0xcd, 0x85, 0x6d, 0x6f, 0xef, 0x48, 0x22],
        ),
        "Core Audio",
    ),
];
/// The one device's name for programs. FMOD reads the digits at fixed places, and looks for the same text again after a
/// change, so it never changes, whatever is plugged in.
const DEVICE_ID: &str = "{0.0.0.00000000}.{68616c6f-6e61-7469-7665-636f72656175}";

/// `IMMDevice::Activate`: the wanted interface, and the game's place for the object, which is not null.
pub type Activate = fn(ctx: *mut GuestCtx, iid: u128, out: *mut u64) -> u32;
static ONE: OnceLock<Activate> = OnceLock::new();

/// From now on the list has one device to play on. For the game's crate, once, before its images are loaded.
pub fn one_sound_device(activate: Activate) -> HostResult<()> {
    ONE.set(activate)
        .map_err(|_| HostError("the game already has its sound device".into()))
}

/// The object in game memory.
#[repr(C)]
struct Object {
    table: u64,
    owners: u32,
    id: u128,
}

host_fn! {
    /// For the objects of [`create`], as are the next two.
    pub fn query_interface(this: *mut Object, iid: *const u128, out: *mut u64) -> u32 {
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
    pub fn add_ref(this: *mut Object) -> u32 {
        // SAFETY: our object.
        unsafe {
            (*this).owners += 1;
            (*this).owners
        }
    }
}
host_fn! {
    pub fn release(this: *mut Object) -> u32 {
        // SAFETY: our object.
        let left = unsafe {
            (*this).owners = (*this).owners.wrapping_sub(1);
            (*this).owners
        };
        if left == 0 && !memory::free(this as u64) {
            loud_stop("Release of a sound object that is not ours");
        }
        left
    }
}
host_fn! {
    fn enum_endpoints[ctx](_this: u64, _flow: u32, _states: u32, out: *mut u64) -> u32 {
        // Also with a device: FMOD has the standard one already and only adds others from here.
        // SAFETY: the game's variable.
        unsafe { create(ctx, COLLECTION, &LIST, out) }
    }
}
/// # Safety
/// `out` is null or the game's variable, and the thread has the turn.
unsafe fn device(ctx: *mut GuestCtx, there: bool, out: *mut u64) -> u32 {
    if out.is_null() {
        return POINTER;
    }
    // SAFETY: the caller's promise.
    unsafe {
        out.write_unaligned(0);
        if there && ONE.get().is_some() {
            create(ctx, DEVICE, &PLAYER, out)
        } else {
            NOT_FOUND
        }
    }
}
host_fn! {
    /// There is nothing to record with.
    fn standard_device[ctx](_this: u64, flow: u32, _role: u32, out: *mut u64) -> u32 {
        const TO_PLAY: u32 = 0;
        // SAFETY: the game's variable.
        unsafe { device(ctx, flow == TO_PLAY, out) }
    }
}
host_fn! {
    fn get_device[ctx](_this: u64, id: u64, out: *mut u64) -> u32 {
        // SAFETY: the game's variable.
        unsafe { device(ctx, id != 0, out) }
    }
}
host_fn! {
    /// Nothing ever changes here, also when headphones come or go, so the game's object is never called.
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

/// A block that the game gives back with `CoTaskMemFree`.
pub fn task_memory(ctx: *mut GuestCtx, bytes: &[u8]) -> Option<u64> {
    let at = memory::allocate(bytes.len() as u64, 16, false, 0, asked_by(ctx))?;
    // SAFETY: a new game block of this size.
    unsafe { (at as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    Some(at)
}
fn wide_text(ctx: *mut GuestCtx, text: &str) -> Option<u64> {
    let units = text.encode_utf16().chain([0]);
    task_memory(ctx, &units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
}

host_fn! {
    fn activate[ctx](_this: u64, iid: *const u128, _place: u32, _more: u64, out: *mut u64) -> u32 {
        if iid.is_null() || out.is_null() {
            return POINTER;
        }
        let Some(activate) = ONE.get() else {
            loud_stop("IMMDevice::Activate without a device")
        };
        // SAFETY: the game's id and variable.
        let iid = unsafe {
            out.write_unaligned(0);
            iid.read_unaligned()
        };
        activate(ctx, iid, out)
    }
}
host_fn! {
    fn open_store[ctx](_this: u64, _access: u32, out: *mut u64) -> u32 {
        // SAFETY: the game's variable.
        unsafe { create(ctx, STORE, &PROPERTIES, out) }
    }
}
host_fn! {
    fn get_id[ctx](_this: u64, out: *mut u64) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        let text = wide_text(ctx, DEVICE_ID);
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(text.unwrap_or(0)) };
        if text.is_some() { OK } else { OUT_OF_MEMORY }
    }
}
host_fn! {
    fn get_state(_this: u64, out: *mut u32) -> u32 {
        /// `DEVICE_STATE_ACTIVE`. Halo 2 asks at every 31st look, and starts its sound anew for any other.
        const ACTIVE: u32 = 1;
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(ACTIVE) };
        OK
    }
}
/// `PROPERTYKEY`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Key {
    of: u128,
    number: u32,
}
host_fn! {
    /// Only the two names. Everything else is "not found" with an empty answer, and above all the number of the device
    /// (`PKEY_AudioEndpoint_GUID`, 1da5d803-d492-4edd-8c23-e0c0ffee7f0e no. 4): with it Halo 2 would make Miles use
    /// DirectSound or nothing (6cb3bd), and there is no DirectSound. Without it Miles goes on to `waveOut`.
    fn get_value[ctx](_this: u64, key: *const Key, out: *mut [u64; 3]) -> u32 {
        const WIDE_TEXT: u64 = 31;
        if key.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's key and its `PROPVARIANT` of 24 bytes.
        unsafe {
            let key = key.read_unaligned();
            out.write_unaligned([0; 3]);
            let name = NAMES.iter().find(|(of, _)| key.number == 2 && *of == { key.of });
            let Some((_, name)) = name else { return NOT_FOUND };
            let Some(text) = wide_text(ctx, name) else { return OUT_OF_MEMORY };
            out.write_unaligned([WIDE_TEXT, text, 0]);
        }
        OK
    }
}

/// Methods that none of the games calls.
macro_rules! never_called {
    ($($call:ident: $name:literal),* $(,)?) => {$(
        unsafe extern "C-unwind" fn $call(_: *mut GuestCtx) {
            loud_stop(concat!("unfinished function MMDevAPI.dll!", $name))
        }
    )*};
}
never_called! {
    store_count: "IPropertyStore::GetCount", store_key: "IPropertyStore::GetAt",
    store_set: "IPropertyStore::SetValue", store_commit: "IPropertyStore::Commit",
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
    "EnumAudioEndpoints" => enum_endpoints, "GetDefaultAudioEndpoint" => standard_device, "GetDevice" => get_device,
    "RegisterEndpointNotificationCallback" => listen, "UnregisterEndpointNotificationCallback" => listen,
};
static LIST: [HostFunction; 5] = methods! { "IMMDeviceCollection":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "GetCount" => count, "Item" => item,
};
static PLAYER: [HostFunction; 7] = methods! { "IMMDevice":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "Activate" => activate, "OpenPropertyStore" => open_store, "GetId" => get_id, "GetState" => get_state,
};
static PROPERTIES: [HostFunction; 8] = methods! { "IPropertyStore":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "GetCount" => store_count, "GetAt" => store_key, "GetValue" => get_value,
    "SetValue" => store_set, "Commit" => store_commit,
};

/// A new object with one owner in `out`. Its first three methods are [`query_interface`], [`add_ref`] and [`release`].
///
/// # Safety
/// `out` is null or the game's variable, and the thread has the turn.
pub unsafe fn create(ctx: *mut GuestCtx, id: u128, methods: &[HostFunction], out: *mut u64) -> u32 {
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

/// `CoCreateInstance` for this class.
///
/// # Safety
/// The game's arguments, on a thread that has the turn.
pub unsafe fn enumerator(ctx: *mut GuestCtx, iid: *const u128, out: *mut u64) -> u32 {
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
/// The same, from `c/ole.c`.
///
/// # Safety
/// As above.
#[unsafe(no_mangle)]
unsafe extern "C" fn hn_w32_sound_devices(
    ctx: *mut GuestCtx,
    iid: *const u128,
    out: *mut u64,
) -> u32 {
    // SAFETY: the caller's promise.
    unsafe { enumerator(ctx, iid, out) }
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
