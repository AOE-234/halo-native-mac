//! Halo CE's sound. Its FMOD, which is part of `halo1.dll`, mixes by itself and plays through WASAPI. It finds the device in
//! `hn_win32::sound_devices` and opens it here.
//!
//! * FMOD opens it three times: once when it starts, and twice because the game then tells it which device to use
//!   (abb7f4). There is one [`Line`] for the whole match, and `Initialize` only empties it.
//! * After that a game thread of FMOD's ("FMOD (WASAPI) feeder thread") asks every 10 ms how much waits, and fills it up.
//!   **That number is FMOD's only clock**, so it follows the output exactly ([`hn_audio::line`]).
//! * FMOD is not told when headphones come or go: macOS moves the output along, and at most 40 ms ever wait.
//!
//! What FMOD never calls stops by name. The number of old wave devices is looked at every second, and FMOD opens its
//! device again whenever it changes, so it always stays 1 to play and 0 to record.
use hn_abi::{
    GuestCtx, HostFunction, HostResult, TurnScheduler, host_fn, host_table, loud_stop,
    services::AudioOutput,
};
use hn_audio::{
    line::Line,
    report,
    source::{Format, Samples},
};
use hn_win32::sound_devices::{self, add_ref, guid, query_interface, release};
use std::{
    ptr::null_mut,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
    },
};

const OK: u32 = 0;
/// `S_FALSE`: not this format, but one much like it.
const NEARLY: u32 = 1;
const POINTER: u32 = 0x8000_4003;
const OUT_OF_MEMORY: u32 = 0x8007_000E;
// `AUDCLNT_E_...`
const NOT_INITIALIZED: u32 = 0x8889_0001;
const TOO_LARGE: u32 = 0x8889_0006;
const UNSUPPORTED_FORMAT: u32 = 0x8889_0008;
const INVALID_SIZE: u32 = 0x8889_0009;

const CLIENT: u128 = guid(
    0x1cb9_ad4c,
    0xdbfa,
    0x4c32,
    [0xb1, 0x78, 0xc2, 0xf5, 0x68, 0xa7, 0x03, 0xb2],
);
const RENDER_CLIENT: u128 = guid(
    0xf294_acfc,
    0x3146,
    0x4483,
    [0xa7, 0xbf, 0xad, 0xdc, 0xa7, 0xc2, 0x60, 0xe2],
);

const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
/// What FMOD keeps full: 40 ms, four of its periods.
const FRAMES: u32 = 1920;
/// Two channels of floats, the larger of the two kinds of sample.
const MOST_BYTES: usize = 4 * CHANNELS;
/// In units of 100 ns: 10 ms.
const PERIOD: i64 = 100_000;

static OUTPUT: OnceLock<(&'static dyn TurnScheduler, AudioOutput)> = OnceLock::new();
static LINE: OnceLock<Line> = OnceLock::new();
/// Game memory for one full buffer, which FMOD writes into.
static PIECE: AtomicU64 = AtomicU64::new(0);
/// FMOD opens the device with 16-bit numbers first. From then on it mixes in floats (116fa5b) and opens it with those.
static FLOATS: AtomicBool = AtomicBool::new(false);
/// Frames that the last `GetBuffer` handed out.
static HANDED_OUT: AtomicU32 = AtomicU32::new(0);

/// Before the images are loaded: from now on there is a sound device to find.
pub fn configure(turns: &'static dyn TurnScheduler, output: AudioOutput) -> HostResult<()> {
    if OUTPUT.set((turns, output)).is_err() {
        return Err("CE audio already configured".to_string().into());
    }
    sound_devices::one_sound_device(activate)
}

fn activate(ctx: *mut GuestCtx, iid: u128, out: *mut u64) -> u32 {
    if iid != CLIENT {
        return sound_devices::NO_INTERFACE;
    }
    // SAFETY: the device's `Activate` gives the game's variable, in the game's turn.
    unsafe { sound_devices::create(ctx, CLIENT, &CLIENT_METHODS, out) }
}

#[cfg(not(test))]
use hn_audio::clock::now;
#[cfg(test)]
static MADE_UP: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
fn now() -> u64 {
    MADE_UP.load(Relaxed)
}

/// Whether it has floats, or the answer to a format that cannot be played.
///
/// # Safety
/// Null, or a `WAVEFORMATEX` with what belongs to it.
unsafe fn fits(format: *const u8) -> Result<bool, u32> {
    if format.is_null() {
        return Err(POINTER);
    }
    // SAFETY: the caller's promise.
    let f = unsafe { Format::read(format as u64) }.map_err(|_| UNSUPPORTED_FORMAT)?;
    match f.samples {
        Samples::Pcm16 | Samples::Float if f.channels == CHANNELS => {}
        _ => return Err(UNSUPPORTED_FORMAT),
    }
    // FMOD then takes the rate of `GetMixFormat` and converts by itself.
    if f.rate != RATE {
        return Err(NEARLY);
    }
    Ok(f.samples == Samples::Float)
}

// --- IAudioClient ---

host_fn! {
    /// Shared, without a window for events. Everything else would be a promise that nobody keeps.
    fn initialize[ctx](_this: u64, mode: u32, flags: u32, _length: i64, _period: i64, format: *const u8, _session: u64) -> u32 {
        if mode != 0 || flags != 0 {
            loud_stop(&format!("IAudioClient::Initialize: mode {mode}, flags {flags:#x}"));
        }
        // SAFETY: the game's format.
        match unsafe { fits(format) } {
            Ok(floats) => FLOATS.store(floats, Relaxed),
            Err(NEARLY) => return UNSUPPORTED_FORMAT,
            Err(why) => return why,
        }
        if PIECE.load(Relaxed) == 0 {
            let Some(at) = sound_devices::task_memory(ctx, &[0; FRAMES as usize * MOST_BYTES]) else {
                return OUT_OF_MEMORY;
            };
            PIECE.store(at, Relaxed);
        }
        match LINE.get() {
            // Opening the Mac's output again would cost time and could click.
            Some(line) => line.clear(),
            None => {
                let Some(&(turns, output)) = OUTPUT.get() else {
                    loud_stop("IAudioClient::Initialize before hn_h1::audio::configure")
                };
                let line = Line::open(turns, output, RATE, CHANNELS, report::way("WASAPI"), now());
                if LINE.set(line).is_err() {
                    loud_stop("IAudioClient::Initialize on two threads at once");
                }
            }
        }
        OK
    }
}
host_fn! {
    fn buffer_size(_this: u64, out: *mut u32) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(FRAMES) };
        OK
    }
}
host_fn! {
    fn current_padding(_this: u64, out: *mut u32) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        let Some(line) = LINE.get() else { return NOT_INITIALIZED };
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(line.waiting(now()) as u32) };
        OK
    }
}
host_fn! {
    fn is_format_supported(_this: u64, mode: u32, format: *const u8, closest: *mut u64) -> u32 {
        const SHARED: u32 = 0;
        if !closest.is_null() {
            // SAFETY: the game's variable.
            unsafe { closest.write_unaligned(0) };
        }
        if mode != SHARED {
            return UNSUPPORTED_FORMAT;
        }
        // SAFETY: the game's format.
        unsafe { fits(format) }.err().unwrap_or(OK)
    }
}
/// `WAVEFORMATEXTENSIBLE`, always in this long form, because FMOD reads the speakers at 0x14 without asking for the
/// length: 2 channels of 32-bit floats, front left and right. Two also on a Mac with more, so that FMOD mixes for stereo.
const MIX_FORMAT: [u8; 40] = [
    0xfe, 0xff, 2, 0, 0x80, 0xbb, 0, 0, 0x00, 0xdc, 0x05, 0, 8, 0, 32, 0, 22, 0, 32, 0, 3, 0, 0, 0,
    3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
host_fn! {
    fn mix_format[ctx](_this: u64, out: *mut u64) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        let format = sound_devices::task_memory(ctx, &MIX_FORMAT);
        // SAFETY: the game's variable.
        unsafe { out.write_unaligned(format.unwrap_or(0)) };
        if format.is_some() { OK } else { OUT_OF_MEMORY }
    }
}
host_fn! {
    fn device_period(_this: u64, usual: *mut i64, least: *mut i64) -> u32 {
        for out in [usual, least] {
            if !out.is_null() {
                // SAFETY: the game's variables.
                unsafe { out.write_unaligned(PERIOD) };
            }
        }
        OK
    }
}
/// The output goes on all the time. Between `Stop` and `Start` an empty line is no gap.
fn fed(yes: bool) -> u32 {
    let Some(line) = LINE.get() else {
        return NOT_INITIALIZED;
    };
    line.set_fed(yes);
    OK
}
host_fn! { fn start(_this: u64) -> u32 { fed(true) } }
host_fn! { fn stop(_this: u64) -> u32 { fed(false) } }
host_fn! {
    fn get_service[ctx](_this: u64, iid: *const u128, out: *mut u64) -> u32 {
        if iid.is_null() || out.is_null() {
            return POINTER;
        }
        // SAFETY: the game's id and variable, in its turn.
        unsafe {
            out.write_unaligned(0);
            if iid.read_unaligned() != RENDER_CLIENT {
                return sound_devices::NO_INTERFACE;
            }
            sound_devices::create(ctx, RENDER_CLIENT, &RENDER_METHODS, out)
        }
    }
}

// --- IAudioRenderClient ---

host_fn! {
    /// `frames` can be 0. The first call after `Initialize` takes all, and FMOD writes nothing into it, so it is empty.
    fn get_buffer(_this: u64, frames: u32, out: *mut *mut u8) -> u32 {
        if out.is_null() {
            return POINTER;
        }
        let Some(line) = LINE.get() else { return NOT_INITIALIZED };
        let free = u64::from(FRAMES).saturating_sub(line.waiting(now()));
        // SAFETY: the game's variable, and the block of `FRAMES` frames that `initialize` made.
        unsafe {
            if u64::from(frames) > free {
                out.write_unaligned(null_mut());
                return TOO_LARGE;
            }
            let piece = PIECE.load(Relaxed) as *mut u8;
            piece.write_bytes(0, frames as usize * MOST_BYTES);
            HANDED_OUT.store(frames, Relaxed);
            out.write_unaligned(piece);
        }
        OK
    }
}
host_fn! {
    fn release_buffer(_this: u64, frames: u32, flags: u32) -> u32 {
        if flags != 0 {
            loud_stop(&format!("IAudioRenderClient::ReleaseBuffer: flags {flags:#x}"));
        }
        let Some(line) = LINE.get() else { return NOT_INITIALIZED };
        if frames > HANDED_OUT.swap(0, Relaxed) {
            return INVALID_SIZE;
        }
        let now = now();
        let piece = PIECE.load(Relaxed);
        let floats = FLOATS.load(Relaxed);
        let mut part = [0.0f32; 480 * CHANNELS];
        let mut done = 0;
        while done < frames as usize {
            let n = (frames as usize - done).min(480);
            for (k, to) in part[..n * CHANNELS].iter_mut().enumerate() {
                let at = done * CHANNELS + k;
                // SAFETY: inside the frames that `get_buffer` handed out.
                *to = unsafe {
                    if floats {
                        (piece as *const f32).add(at).read_unaligned()
                    } else {
                        f32::from((piece as *const i16).add(at).read_unaligned()) / 32768.0
                    }
                };
            }
            // There is room for a whole second. Only an output that asks for nothing while FMOD opens it again and
            // again could fill that, and then nobody hears this piece either.
            line.write(&part[..n * CHANNELS], now);
            done += n;
        }
        OK
    }
}

/// Methods that FMOD never calls.
macro_rules! never_called {
    ($($call:ident: $name:literal),* $(,)?) => {$(
        unsafe extern "C-unwind" fn $call(_: *mut GuestCtx) {
            loud_stop(concat!("unfinished function AudioSes.dll!", $name))
        }
    )*};
}
never_called! {
    latency: "IAudioClient::GetStreamLatency", reset: "IAudioClient::Reset",
    event_handle: "IAudioClient::SetEventHandle",
}
macro_rules! methods {
    ($of:literal: $($name:literal => $call:ident),* $(,)?) => {
        [$(HostFunction { dll: "AudioSes.dll", name: concat!($of, "::", $name), call: $call, finished: true }),*]
    };
}
// In the order of Microsoft's `audioclient.h`.
static CLIENT_METHODS: [HostFunction; 15] = methods! { "IAudioClient":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "Initialize" => initialize, "GetBufferSize" => buffer_size, "GetStreamLatency" => latency,
    "GetCurrentPadding" => current_padding, "IsFormatSupported" => is_format_supported,
    "GetMixFormat" => mix_format, "GetDevicePeriod" => device_period, "Start" => start, "Stop" => stop,
    "Reset" => reset, "SetEventHandle" => event_handle, "GetService" => get_service,
};
static RENDER_METHODS: [HostFunction; 5] = methods! { "IAudioRenderClient":
    "QueryInterface" => query_interface, "AddRef" => add_ref, "Release" => release,
    "GetBuffer" => get_buffer, "ReleaseBuffer" => release_buffer,
};

// --- WinMM ---

host_fn! { fn waveOutGetNumDevs() -> u32 { 1 } }
host_fn! { fn waveInGetDevCapsA() -> u32 { 2 } }
/// FMOD's WinMM output is never taken, so hn-win32's "no such device" is right for the rest.
pub static FUNCTIONS: &[HostFunction] =
    host_table! {"winmm.dll":waveOutGetNumDevs,waveInGetDevCapsA};

#[cfg(test)]
mod tests;
