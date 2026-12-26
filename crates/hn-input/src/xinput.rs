//! The XInput functions, as the game calls them.
//!
//! The engines import none of them by name: they load `xinput1_4.dll` or `xinput9_1_0.dll` while running and ask for
//! `XInputGetState` and `XInputSetState`; Halo 2 also asks for `XInputGetCapabilities`. So the loader must answer
//! `LoadLibrary` and `GetProcAddress` from [`XINPUT1_4`] and [`XINPUT9_1_0`].
//!
//! Nothing here waits: the game holds the turn while it calls.
use crate::{Input, Motors, PLAYERS, button};
use hn_abi::{HostFunction, InputHost, host_fn, host_table, loud_stop, services::PadState};
use std::sync::{Arc, PoisonError, RwLock};

/// Windows error numbers.
pub const SUCCESS: u32 = 0;
pub const BAD_ARGUMENTS: u32 = 160;
pub const NOT_CONNECTED: u32 = 1167;

/// `XINPUT_STATE`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub packet: u32,
    pub gamepad: PadState,
}
const _: () = assert!(size_of::<State>() == 16);

/// `XINPUT_VIBRATION`: left is the heavy motor.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vibration {
    pub left: u16,
    pub right: u16,
}
const _: () = assert!(size_of::<Vibration>() == 4);

/// `XINPUT_CAPABILITIES`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub kind: u8,
    pub subtype: u8,
    pub flags: u16,
    pub gamepad: PadState,
    pub vibration: Vibration,
}
const _: () = assert!(size_of::<Capabilities>() == 20);

/// `XInputGetState`. A controller that is not there leaves `state` as it was.
pub fn get_state(input: &Input, user: u32, state: &mut State) -> u32 {
    if user as usize >= PLAYERS {
        return BAD_ARGUMENTS;
    }
    let Some((packet, gamepad)) = input.packet(user as usize) else {
        return NOT_CONNECTED;
    };
    *state = State { packet, gamepad };
    SUCCESS
}

/// `XInputSetState`. A controller without motors accepts it, as Windows does.
pub fn set_state(input: &Input, user: u32, vibration: Vibration) -> u32 {
    if user as usize >= PLAYERS {
        return BAD_ARGUMENTS;
    }
    if input.pad(user as usize).is_none() {
        return NOT_CONNECTED;
    }
    input.rumble(user as usize, vibration.left, vibration.right);
    SUCCESS
}

/// `XInputGetCapabilities`. Every controller is a gamepad with all XInput buttons. The only flag is 1, "gamepads only".
pub fn capabilities(input: &Input, user: u32, flags: u32, out: &mut Capabilities) -> u32 {
    if user as usize >= PLAYERS || flags > 1 {
        return BAD_ARGUMENTS;
    }
    if input.pad(user as usize).is_none() {
        return NOT_CONNECTED;
    }
    let Motors { low, high } = if input.can_rumble(user as usize) {
        Motors {
            low: 0xffff,
            high: 0xffff,
        }
    } else {
        Motors::default()
    };
    // All bits of a field that can change.
    *out = Capabilities {
        kind: 1,    // XINPUT_DEVTYPE_GAMEPAD
        subtype: 1, // XINPUT_DEVSUBTYPE_GAMEPAD
        flags: 0,
        gamepad: PadState {
            buttons: button::ALL,
            left_trigger: 0xff,
            right_trigger: 0xff,
            left_x: -1,
            left_y: -1,
            right_x: -1,
            right_y: -1,
        },
        vibration: Vibration {
            left: low,
            right: high,
        },
    };
    SUCCESS
}

static INSTALLED: RwLock<Option<Arc<Input>>> = RwLock::new(None);

/// The input the game's calls go to. Install it before the engine starts.
pub fn install(input: Arc<Input>) {
    *INSTALLED.write().unwrap_or_else(PoisonError::into_inner) = Some(input);
}

fn installed(function: &str) -> Arc<Input> {
    let input = INSTALLED.read().unwrap_or_else(PoisonError::into_inner);
    input
        .clone()
        .unwrap_or_else(|| loud_stop(&format!("{function} before hn_input::xinput::install")))
}

/// Runs `f` on a copy and writes it back, because game memory may lie on any address.
fn on_copy<T: Copy + Default>(out: *mut T, f: impl FnOnce(&mut T) -> u32) -> u32 {
    if out.is_null() {
        return BAD_ARGUMENTS;
    }
    let mut value = T::default();
    let result = f(&mut value);
    if result == SUCCESS {
        // SAFETY: the game passed a place for one `T`; not null, and any address will do.
        unsafe { out.write_unaligned(value) };
    }
    result
}

host_fn! {
    pub fn XInputGetState(user: u32, state: *mut State) -> u32 {
        on_copy(state, |s| get_state(&installed("XInputGetState"), user, s))
    }
}
host_fn! {
    pub fn XInputSetState(user: u32, vibration: *const Vibration) -> u32 {
        if vibration.is_null() {
            return BAD_ARGUMENTS;
        }
        // SAFETY: the game passed one `Vibration`.
        let vibration = unsafe { vibration.read_unaligned() };
        set_state(&installed("XInputSetState"), user, vibration)
    }
}
host_fn! {
    pub fn XInputGetCapabilities(user: u32, flags: u32, out: *mut Capabilities) -> u32 {
        on_copy(out, |c| capabilities(&installed("XInputGetCapabilities"), user, flags, c))
    }
}
host_fn! {
    pub fn XInputEnable(on: i32) {
        installed("XInputEnable").enable(on != 0);
    }
}

/// No engine asks for the unfinished ones; if one ever does, the program stops and names it.
pub static XINPUT1_4: &[HostFunction] = host_table! {
    "XINPUT1_4.dll": XInputGetState, XInputSetState, XInputGetCapabilities, XInputEnable;
    unfinished: XInputGetAudioDeviceIds, XInputGetBatteryInformation, XInputGetKeystroke
};
/// Windows' older file has no `XInputEnable`.
pub static XINPUT9_1_0: &[HostFunction] = host_table! {
    "XINPUT9_1_0.dll": XInputGetState, XInputSetState, XInputGetCapabilities;
    unfinished: XInputGetDSoundAudioDeviceGuids
};
