//! What the game calls: `XAudio2_9Redist.dll`'s functions, and the methods of its objects.
//!
//! The method tables have the order of Microsoft's `xaudio2.h` for version 2.9. Halo 3, ODST and Reach load these as
//! they are; Halo 4 and Groundhog come through `hn-h4/src/xaudio27.rs`. Written first for what Halo 3 calls (4
//! functions, and of the methods those that make, join, start, stop, feed, tune and end voices); the others are here
//! because the Bink player gets the same `IXAudio2`.
use crate::{
    AudioServices, XAudioHost, clock,
    dsp::{FilterDesc, speaker_mask},
    effects,
    engine::{Change, Engine, NO_PITCH, NewVoice, TABLE_BYTES, VoiceId, VoiceKind},
    guest::{read, write},
    reverb::Reverb,
    source::{BadFormat, BufferDesc, Format, Source},
    x3d,
};
use hn_abi::{AudioHost, GuestCtx, HostFunction, host_fn, loud_stop, memory::Protection};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering::*},
};

pub mod hresult {
    pub const OK: u32 = 0;
    pub const INVALID_CALL: u32 = 0x8896_0001;
    pub const XAPO_CREATION_FAILED: u32 = 0x8896_0003;
    pub const FORMAT_UNSUPPORTED: u32 = 0x8897_0001;
    pub const NO_INTERFACE: u32 = 0x8000_4002;
    pub const POINTER: u32 = 0x8000_4003;
    pub const INVALID_ARGUMENT: u32 = 0x8007_0057;
    /// `ERROR_NOT_FOUND`, what Windows says without a sound output.
    pub const NO_DEVICE: u32 = 0x8007_0490;
}
use hresult::{INVALID_CALL, NO_INTERFACE, OK, POINTER};

const DLL: &str = "XAudio2_9Redist.dll";

macro_rules! methods {
    ($interface:literal: $($name:literal => $call:ident),* $(,)?) => {
        &[$(HostFunction { dll: DLL, name: concat!($interface, "::", $name), call: $call, finished: true }),*]
    };
}

/// `IXAudio2`, then the three kinds of voice, in the order `engine` numbers them.
pub(crate) static TABLES: [&[HostFunction]; 4] = [ENGINE, MASTER, SUBMIX, SOURCE];

const ENGINE: &[HostFunction] = methods! { "IXAudio2":
    "QueryInterface" => e_query, "AddRef" => e_add_ref, "Release" => e_release,
    "RegisterForCallbacks" => e_register, "UnregisterForCallbacks" => e_unregister,
    "CreateSourceVoice" => e_source, "CreateSubmixVoice" => e_submix, "CreateMasteringVoice" => e_master,
    "StartEngine" => e_start, "StopEngine" => e_stop, "CommitChanges" => e_commit,
    "GetPerformanceData" => e_performance, "SetDebugConfiguration" => e_debug,
};

macro_rules! voice_methods {
    ($interface:literal: $($name:literal => $call:ident),* $(,)?) => {
        methods! { $interface:
            "GetVoiceDetails" => v_details, "SetOutputVoices" => v_set_sends, "SetEffectChain" => v_set_effects,
            "EnableEffect" => v_enable, "DisableEffect" => v_disable, "GetEffectState" => v_effect_state,
            "SetEffectParameters" => v_set_parameters, "GetEffectParameters" => v_get_parameters,
            "SetFilterParameters" => v_set_filter, "GetFilterParameters" => v_get_filter,
            "SetOutputFilterParameters" => v_set_send_filter, "GetOutputFilterParameters" => v_get_send_filter,
            "SetVolume" => v_set_volume, "GetVolume" => v_get_volume,
            "SetChannelVolumes" => v_set_channels, "GetChannelVolumes" => v_get_channels,
            "SetOutputMatrix" => v_set_levels, "GetOutputMatrix" => v_get_levels, "DestroyVoice" => v_destroy,
            $($name => $call),*
        }
    };
}
const MASTER: &[HostFunction] =
    voice_methods! { "IXAudio2MasteringVoice": "GetChannelMask" => m_mask };
const SUBMIX: &[HostFunction] = voice_methods! { "IXAudio2SubmixVoice": };
const SOURCE: &[HostFunction] = voice_methods! { "IXAudio2SourceVoice":
    "Start" => s_start, "Stop" => s_stop, "SubmitSourceBuffer" => s_submit, "FlushSourceBuffers" => s_flush,
    "Discontinuity" => s_discontinuity, "ExitLoop" => s_exit_loop, "GetState" => s_state,
    "SetFrequencyRatio" => s_set_ratio, "GetFrequencyRatio" => s_get_ratio, "SetSourceSampleRate" => s_set_rate,
};

macro_rules! unfinished {
    ($name:literal) => {{
        unsafe extern "C-unwind" fn stop(_: *mut GuestCtx) {
            loud_stop(concat!("unfinished function XAudio2_9Redist.dll!", $name))
        }
        stop
    }};
}
macro_rules! exports {
    ($($number:literal $name:literal $call:expr, $finished:literal;)*) => {
        &[$(
            HostFunction { dll: DLL, name: $number, call: $call, finished: $finished },
            HostFunction { dll: DLL, name: $name, call: $call, finished: $finished },
        )*]
    };
}
/// The functions of the file, by number as the game imports them (`#1`) and by name.
pub static XAUDIO2_9REDIST: &[HostFunction] = exports! {
    "#1" "XAudio2Create" XAudio2Create, true;
    "#2" "CreateAudioReverb" CreateAudioReverb, true;
    "#3" "CreateAudioVolumeMeter" unfinished!("CreateAudioVolumeMeter"), false;
    "#4" "CreateFX" unfinished!("CreateFX"), false;
    "#5" "X3DAudioCalculate" X3DAudioCalculate, true;
    "#6" "X3DAudioInitialize" X3DAudioInitialize, true;
};

// Every `unsafe` below rests on the same promise: the game passes what the interface asks for, and holds the turn.

fn installed(what: &str) -> &'static XAudioHost {
    match XAudioHost::installed() {
        Some((host, _)) => host,
        None => loud_stop(&format!(
            "{what} was called before the app installed its sound"
        )),
    }
}

fn result(done: Result<(), u32>) -> u32 {
    done.err().unwrap_or(OK)
}

// --- the functions ---

host_fn! {
    fn XAudio2Create(out: u64, flags: u32, _processor: u32) -> u32 {
        /// `XAUDIO2_1024_QUANTUM`.
        const LONG_PASSES: u32 = 0x8000;
        installed("XAudio2Create");
        let Some((host, output)) = XAudioHost::installed() else { return POINTER };
        if out == 0 {
            return POINTER;
        }
        if flags & LONG_PASSES != 0 {
            loud_stop("XAudio2Create: passes of 1024 frames are not written");
        }
        match host.create_engine(*output) {
            Ok(engine) => {
                // SAFETY: see above.
                unsafe { write(out, engine) };
                OK
            }
            Err(e) => loud_stop(&format!("XAudio2Create: {e}")),
        }
    }
}

host_fn! {
    fn X3DAudioInitialize(mask: u32, speed_of_sound: f32, out: u64) -> u32 {
        match x3d::handle(mask, speed_of_sound).filter(|_| out != 0) {
            Some(handle) => {
                // SAFETY: see above.
                unsafe { write(out, handle) };
                OK
            }
            None => INVALID_CALL,
        }
    }
}

host_fn! {
    fn X3DAudioCalculate(handle: u64, listener: u64, emitter: u64, flags: u32, settings: u64) {
        if [handle, listener, emitter, settings].contains(&0) {
            loud_stop("X3DAudioCalculate with a null pointer");
        }
        // SAFETY: see above.
        unsafe { x3d::calculate(handle, listener, emitter, flags, settings) };
    }
}

// --- the built-in reverb, an effect object of our own ---

struct ReverbObject {
    refs: AtomicU32,
    reverb: Arc<Mutex<Reverb>>,
}
/// Address of `ReverbObject` behind the method table's.
const INSIDE: u64 = 8;

/// `IXAPO`. Voices recognize the object and run the reverb themselves, so nobody calls the methods after `Release`.
const REVERB: &[HostFunction] = &[
    HostFunction {
        dll: DLL,
        name: "AudioReverb::QueryInterface",
        call: r_query,
        finished: true,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::AddRef",
        call: r_add_ref,
        finished: true,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::Release",
        call: r_release,
        finished: true,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::GetRegistrationProperties",
        call: unfinished!("AudioReverb::GetRegistrationProperties"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::IsInputFormatSupported",
        call: unfinished!("AudioReverb::IsInputFormatSupported"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::IsOutputFormatSupported",
        call: unfinished!("AudioReverb::IsOutputFormatSupported"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::Initialize",
        call: unfinished!("AudioReverb::Initialize"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::Reset",
        call: unfinished!("AudioReverb::Reset"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::LockForProcess",
        call: unfinished!("AudioReverb::LockForProcess"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::UnlockForProcess",
        call: unfinished!("AudioReverb::UnlockForProcess"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::Process",
        call: unfinished!("AudioReverb::Process"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::CalcInputFrames",
        call: unfinished!("AudioReverb::CalcInputFrames"),
        finished: false,
    },
    HostFunction {
        dll: DLL,
        name: "AudioReverb::CalcOutputFrames",
        call: unfinished!("AudioReverb::CalcOutputFrames"),
        finished: false,
    },
];

host_fn! {
    fn CreateAudioReverb(out: u64) -> u32 {
        let services = &installed("CreateAudioReverb").services;
        if out == 0 {
            return POINTER;
        }
        // SAFETY: see above.
        unsafe { write(out, new_reverb(services)) };
        OK
    }
}

/// A block of game memory: the object, then its method table.
fn new_reverb(services: &AudioServices) -> u64 {
    let size = 1 << 14;
    let at = match services.windows.allocate(None, size, Protection::ReadWrite) {
        Ok(memory) => memory.address,
        Err(e) => loud_stop(&format!("CreateAudioReverb: {e}")),
    };
    let inside = Box::new(ReverbObject {
        refs: AtomicU32::new(1),
        reverb: Arc::new(Mutex::new(Reverb::new(48_000))),
    });
    let table = at + 64;
    // SAFETY: inside the new block.
    unsafe {
        write(at, table);
        write(at + INSIDE, Box::into_raw(inside) as u64);
        for (n, function) in REVERB.iter().enumerate() {
            write(table + 8 * n as u64, services.images.address_of(function));
        }
    }
    at
}

/// The reverb behind an effect object, if it is one of ours.
///
/// # Safety
/// `object` is an object with the methods of `IUnknown` at least.
pub(crate) unsafe fn reverb_at(
    services: &AudioServices,
    object: u64,
) -> Option<Arc<Mutex<Reverb>>> {
    let ours = services.images.address_of(&REVERB[0]);
    // SAFETY: the caller's promise; the object is ours if its first method is.
    unsafe {
        let first: u64 = read(read::<u64>(object));
        (first == ours).then(|| {
            (*read::<*const ReverbObject>(object + INSIDE))
                .reverb
                .clone()
        })
    }
}

/// # Safety
/// `object` is from [`new_reverb`] and alive.
pub(crate) unsafe fn reverb_add_ref(object: u64) -> u32 {
    // SAFETY: the caller's promise.
    unsafe {
        (*read::<*const ReverbObject>(object + INSIDE))
            .refs
            .fetch_add(1, Relaxed)
            + 1
    }
}

/// # Safety
/// As for [`reverb_add_ref`], and the caller has a reference.
pub(crate) unsafe fn reverb_release(services: &AudioServices, object: u64) -> u32 {
    // SAFETY: the caller's promise.
    unsafe {
        let inside: *mut ReverbObject = read(object + INSIDE);
        let left = (*inside).refs.fetch_sub(1, AcqRel) - 1;
        if left == 0 {
            drop(Box::from_raw(inside));
            if let Err(e) = services.windows.free(object) {
                loud_stop(&format!("AudioReverb::Release: {e}"));
            }
        }
        left
    }
}

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IXAUDIO2: [u8; 16] = [
    0xcf, 0xe3, 0x02, 0x2b, 0x0b, 0x2e, 0xc3, 0x4e, 0xbe, 0x45, 0x1b, 0x2a, 0x3f, 0xe7, 0x21, 0x0d,
];

/// `QueryInterface` for an object that is `known`.
///
/// # Safety
/// `id` and `out` are null or the game's.
unsafe fn query(object: u64, id: u64, out: u64, known: &[[u8; 16]], add_ref: impl FnOnce()) -> u32 {
    if id == 0 || out == 0 {
        return POINTER;
    }
    // SAFETY: the caller's promise.
    let good = unsafe { known.contains(&read(id)) };
    if good {
        add_ref();
    }
    // SAFETY: the caller's promise.
    unsafe { write(out, if good { object } else { 0 }) };
    if good { OK } else { NO_INTERFACE }
}

host_fn! {
    fn r_query(this: u64, id: u64, out: u64) -> u32 {
        // SAFETY: see above.
        unsafe {
            query(this, id, out, &[IID_IUNKNOWN, effects::IID_IXAPO], || {
                reverb_add_ref(this);
            })
        }
    }
}
host_fn! {
    // SAFETY: see above.
    fn r_add_ref(this: u64) -> u32 { unsafe { reverb_add_ref(this) } }
}
host_fn! {
    fn r_release(this: u64) -> u32 {
        // SAFETY: see above.
        unsafe { reverb_release(&installed("AudioReverb::Release").services, this) }
    }
}

// --- IXAudio2 ---

macro_rules! engine_of {
    ($this:ident, $method:literal) => {
        // SAFETY: see above.
        unsafe { Engine::find($this, concat!("IXAudio2::", $method)) }.0
    };
}

host_fn! {
    fn e_query(this: u64, id: u64, out: u64) -> u32 {
        let engine = engine_of!(this, "QueryInterface");
        // SAFETY: see above.
        unsafe {
            query(this, id, out, &[IID_IUNKNOWN, IID_IXAUDIO2], || {
                engine.add_ref();
            })
        }
    }
}
host_fn! {
    fn e_add_ref(this: u64) -> u32 { engine_of!(this, "AddRef").add_ref() }
}
host_fn! {
    fn e_release[ctx](this: u64) -> u32 {
        // SAFETY: see above.
        unsafe { Engine::release(this,ctx) }
    }
}
host_fn! {
    fn e_register(this: u64, callback: u64) -> u32 {
        if callback == 0 {
            return INVALID_CALL;
        }
        engine_of!(this, "RegisterForCallbacks").state().engine_callbacks.push(callback);
        OK
    }
}
host_fn! {
    fn e_unregister(this: u64, callback: u64) {
        let mut state = engine_of!(this, "UnregisterForCallbacks").state();
        if let Some(n) = state.engine_callbacks.iter().position(|&c| c == callback) {
            state.engine_callbacks.remove(n);
        }
    }
}

/// Makes the voice and tells the game its address.
fn make(ctx: *mut GuestCtx, engine: &Engine, out: u64, new: NewVoice) -> u32 {
    // SAFETY: see above.
    unsafe {
        match engine.new_voice(ctx, new) {
            Ok(voice) => {
                write(out, voice);
                OK
            }
            Err(hr) => {
                write(out, 0u64);
                hr
            }
        }
    }
}

host_fn! {
    fn e_source[ctx](this: u64, out: u64, format: u64, flags: u32, most_ratio: f32, callback: u64, sends: u64, effects: u64) -> u32 {
        let engine = engine_of!(this, "CreateSourceVoice");
        if out == 0 || format == 0 || !(1.0 / 1024.0..=1024.0).contains(&most_ratio) {
            return INVALID_CALL;
        }
        // SAFETY: see above.
        let format = match unsafe { Format::read(format) } {
            Ok(format) => format,
            Err(BadFormat::Invalid) => return INVALID_CALL,
            Err(BadFormat::NoDecoder(tag)) => {
                loud_stop(&format!("IXAudio2::CreateSourceVoice: no decoder for sound format {tag:#x}"))
            }
        };
        make(ctx, engine, out, NewVoice {
            kind: VoiceKind::Source,
            flags,
            channels: format.channels,
            rate: format.rate,
            stage: 0,
            most_ratio,
            callback,
            source: Some(Source::new(format)),
            sends,
            effects,
        })
    }
}

fn bus(kind: VoiceKind, flags: u32, channels: u32, rate: u32) -> NewVoice {
    NewVoice {
        kind,
        flags,
        channels: channels as usize,
        rate,
        stage: 0,
        most_ratio: 1.0,
        callback: 0,
        source: None,
        sends: 0,
        effects: 0,
    }
}

host_fn! {
    fn e_submix[ctx](this: u64, out: u64, channels: u32, rate: u32, flags: u32, stage: u32, sends: u64, effects: u64) -> u32 {
        let engine = engine_of!(this, "CreateSubmixVoice");
        if out == 0 {
            return INVALID_CALL;
        }
        // The first submixes work after all sources, so their stage is above a source's.
        let stage = stage.saturating_add(1);
        make(ctx, engine, out, NewVoice { stage, sends, effects, ..bus(VoiceKind::Submix, flags, channels, rate) })
    }
}
host_fn! {
    fn e_master[ctx](this: u64, out: u64, channels: u32, rate: u32, flags: u32, _device: u64, effects: u64, _category: u32) -> u32 {
        let engine = engine_of!(this, "CreateMasteringVoice");
        if out == 0 {
            return INVALID_CALL;
        }
        // 0 is the output's own.
        let channels = if channels == 0 { 2 } else { channels };
        let rate = if rate == 0 { 48_000 } else { rate };
        make(ctx, engine, out, NewVoice { effects, ..bus(VoiceKind::Master, flags, channels, rate) })
    }
}
host_fn! {
    fn e_start(this: u64) -> u32 {
        engine_of!(this, "StartEngine").set_running(true);
        OK
    }
}
host_fn! {
    fn e_stop(this: u64) { engine_of!(this, "StopEngine").set_running(false); }
}
host_fn! {
    fn e_commit(this: u64, set: u32) -> u32 {
        engine_of!(this, "CommitChanges").state().commit(set);
        OK
    }
}
host_fn! {
    fn e_performance(this: u64, out: u64) {
        /// `XAUDIO2_PERFORMANCE_DATA`. Times are in nanoseconds: the game has no use for this Mac's cycles.
        #[repr(C, packed)]
        #[derive(Clone, Copy)]
        struct Performance {
            sound_time: u64,
            all_time: u64,
            shortest_pass: u32,
            longest_pass: u32,
            memory: u32,
            waiting: u32,
            glitches: u32,
            sources: [u32; 2],
            submixes: u32,
            rate_changes: u32,
            level_tables: u32,
            xma: [u32; 2],
        }
        const _: () = assert!(size_of::<Performance>() == 64);
        let engine = engine_of!(this, "GetPerformanceData");
        let state = engine.state();
        let count = |f: &dyn Fn(&crate::engine::Voice) -> bool| state.voices().filter(|v| f(v)).count() as u32;
        let data = Performance {
            sound_time: engine.stats.mixed.load(Relaxed),
            all_time: clock::now(),
            shortest_pass: 0,
            longest_pass: 0,
            memory: 0,
            waiting: state.output.as_ref().map_or(0, |o| o.ring.waiting() as u32),
            glitches: engine.stats.gaps.load(Relaxed) as u32,
            sources: [count(&|v| v.running), count(&|v| v.kind == VoiceKind::Source)],
            submixes: count(&|v| v.kind == VoiceKind::Submix),
            rate_changes: 0,
            level_tables: 0,
            xma: [0; 2],
        };
        if out != 0 {
            // SAFETY: see above.
            unsafe { write(out, data) };
        }
    }
}
host_fn! {
    /// Asks for messages in a debugger. There is none.
    fn e_debug(this: u64, _configuration: u64, _reserved: u64) { engine_of!(this, "SetDebugConfiguration"); }
}

// --- every voice ---

macro_rules! voice_of {
    ($this:ident, $method:literal) => {
        // SAFETY: see above.
        unsafe { Engine::find($this, concat!("IXAudio2Voice::", $method)) }
    };
}
/// Reads something from a voice under the lock.
macro_rules! with_voice {
    ($engine:ident, $id:ident, |$voice:ident| $body:expr) => {
        match $engine.state().voice($id) {
            Some($voice) => $body,
            None => loud_stop("XAudio2: a voice without its insides"),
        }
    };
}

/// A voice in an argument. 0 is none.
fn target(object: u64) -> Option<VoiceId> {
    // SAFETY: see above.
    unsafe { Engine::voice_at(object, "an argument") }
}

host_fn! {
    fn v_details(this: u64, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetVoiceDetails");
        let details = with_voice!(engine, id, |v| [v.flags, v.flags, v.channels as u32, v.rate]);
        // SAFETY: see above.
        unsafe { write(out, details) };
    }
}
host_fn! {
    fn v_set_sends(this: u64, sends: u64) -> u32 {
        let (engine, id) = voice_of!(this, "SetOutputVoices");
        // SAFETY: see above.
        result(unsafe { engine.set_sends(id, sends) })
    }
}
host_fn! {
    fn v_set_effects[ctx](this: u64, chain: u64) -> u32 {
        let (engine, id) = voice_of!(this, "SetEffectChain");
        // SAFETY: see above.
        result(unsafe { engine.set_effects(ctx, id, chain) })
    }
}

fn enable(this: u64, effect: u32, enabled: bool, later: u32) -> u32 {
    let (engine, id) = voice_of!(this, "EnableEffect or DisableEffect");
    let mut state = engine.state();
    if state.voice(id).and_then(|v| v.effect(effect)).is_none() {
        return INVALID_CALL;
    }
    state.change(id, Change::Effect(effect, enabled), later);
    OK
}
host_fn! {
    fn v_enable(this: u64, effect: u32, later: u32) -> u32 { enable(this, effect, true, later) }
}
host_fn! {
    fn v_disable(this: u64, effect: u32, later: u32) -> u32 { enable(this, effect, false, later) }
}
host_fn! {
    fn v_effect_state(this: u64, effect: u32, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetEffectState");
        let enabled = with_voice!(engine, id, |v| v.effect(effect).is_some_and(|e| e.enabled));
        // SAFETY: see above.
        unsafe { write(out, u32::from(enabled)) };
    }
}
host_fn! {
    fn v_set_parameters(this: u64, effect: u32, settings: u64, bytes: u32, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetEffectParameters");
        let mut state = engine.state();
        let Some(its) = state.voice(id).and_then(|v| v.effect(effect)) else { return INVALID_CALL };
        // SAFETY: see above.
        match unsafe { its.settings(settings, bytes) } {
            Ok(copy) => state.change(id, Change::EffectSettings(effect, copy), later),
            Err(hr) => return hr,
        }
        OK
    }
}
host_fn! {
    fn v_get_parameters[ctx](this: u64, effect: u32, out: u64, bytes: u32) -> u32 {
        let (engine, id) = voice_of!(this, "GetEffectParameters");
        let parameters = {
            let mut state = engine.state();
            let Some(its) = state.voice(id).and_then(|v| v.effect(effect)) else { return INVALID_CALL };
            match its.kind {
                effects::Kind::Game { parameters, .. } => parameters,
                effects::Kind::Reverb { .. } => loud_stop("unfinished method: GetEffectParameters of the reverb"),
            }
        };
        if parameters == 0 || out == 0 {
            return INVALID_CALL;
        }
        // SAFETY: see above.
        unsafe { effects::get_parameters(&engine.services, ctx, parameters, out, bytes) };
        OK
    }
}

/// Filter settings of the game, if they are allowed.
fn filter_at(at: u64) -> Option<FilterDesc> {
    // SAFETY: see above.
    (at != 0)
        .then(|| unsafe { read::<FilterDesc>(at) })
        .filter(FilterDesc::is_valid)
}
host_fn! {
    fn v_set_filter(this: u64, settings: u64, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetFilterParameters");
        let mut state = engine.state();
        let has_one = state.voice(id).is_some_and(|v| v.filter().is_some());
        match filter_at(settings).filter(|_| has_one) {
            Some(desc) => state.change(id, Change::Filter(desc), later),
            None => return INVALID_CALL,
        }
        OK
    }
}
host_fn! {
    fn v_get_filter(this: u64, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetFilterParameters");
        if let Some(desc) = with_voice!(engine, id, |v| v.filter()) {
            // SAFETY: see above.
            unsafe { write(out, desc) };
        }
    }
}
host_fn! {
    fn v_set_send_filter(this: u64, to: u64, settings: u64, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetOutputFilterParameters");
        let to = target(to);
        let mut state = engine.state();
        let has_one = state.send_filter(id, to).is_some();
        match (state.send_target(id, to), filter_at(settings)) {
            (Some(to), Some(desc)) if has_one => state.change(id, Change::SendFilter(to, desc), later),
            _ => return INVALID_CALL,
        }
        OK
    }
}
host_fn! {
    fn v_get_send_filter(this: u64, to: u64, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetOutputFilterParameters");
        if let Some(desc) = engine.state().send_filter(id, target(to)) {
            // SAFETY: see above.
            unsafe { write(out, desc) };
        }
    }
}

/// `XAUDIO2_MAX_VOLUME_LEVEL`. Not true for "not a number".
fn allowed(level: f32) -> bool {
    level.abs() <= 16_777_216.0
}
/// Levels of the game, if there are some and all are allowed.
fn levels_at(at: u64, count: usize) -> Option<Vec<f32>> {
    // SAFETY: see above.
    let levels: Vec<f32> = (0..count as u64)
        .map(|n| unsafe { read(at + 4 * n) })
        .collect();
    levels.iter().all(|&l| allowed(l)).then_some(levels)
}
/// # Safety
/// Room for them at `out`.
unsafe fn write_all(out: u64, values: &[f32]) {
    for (value, n) in values.iter().zip(0..) {
        // SAFETY: the caller's promise.
        unsafe { write(out + 4 * n, *value) };
    }
}

host_fn! {
    fn v_set_volume(this: u64, volume: f32, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetVolume");
        if !allowed(volume) {
            return INVALID_CALL;
        }
        engine.state().change(id, Change::Volume(volume), later);
        OK
    }
}
host_fn! {
    fn v_get_volume(this: u64, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetVolume");
        // SAFETY: see above.
        unsafe { write(out, with_voice!(engine, id, |v| v.volume)) };
    }
}
host_fn! {
    fn v_set_channels(this: u64, count: u32, volumes: u64, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetChannelVolumes");
        let mut state = engine.state();
        let channels = state.voice(id).map_or(0, |v| v.out_channels());
        if volumes == 0 || count as usize != channels {
            return INVALID_CALL;
        }
        match levels_at(volumes, channels) {
            Some(volumes) => state.change(id, Change::ChannelVolumes(volumes), later),
            None => return INVALID_CALL,
        }
        OK
    }
}
host_fn! {
    fn v_get_channels(this: u64, count: u32, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetChannelVolumes");
        let volumes = with_voice!(engine, id, |v| v.channel_volumes.clone());
        if volumes.len() == count as usize {
            // SAFETY: see above.
            unsafe { write_all(out, &volumes) };
        }
    }
}
host_fn! {
    fn v_set_levels(this: u64, to: u64, from_channels: u32, to_channels: u32, levels: u64, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetOutputMatrix");
        let to = target(to);
        let mut state = engine.state();
        let from = state.voice(id).map(|v| v.out_channels());
        let Some(to) = state.send_target(id, to) else { return INVALID_CALL };
        let into = state.voice(to).map(|v| v.channels);
        let (from_channels, to_channels) = (from_channels as usize, to_channels as usize);
        if levels == 0 || from != Some(from_channels) || into != Some(to_channels) {
            return INVALID_CALL;
        }
        match levels_at(levels, from_channels * to_channels) {
            Some(levels) => state.change(id, Change::Levels(to, levels), later),
            None => return INVALID_CALL,
        }
        OK
    }
}
host_fn! {
    fn v_get_levels(this: u64, to: u64, from_channels: u32, to_channels: u32, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetOutputMatrix");
        if let Some(levels) = engine.state().levels(id, target(to))
            && levels.len() == from_channels as usize * to_channels as usize
        {
            // SAFETY: see above.
            unsafe { write_all(out, levels) };
        }
    }
}
host_fn! {
    fn v_destroy[ctx](this: u64) {
        let (engine, id) = voice_of!(this, "DestroyVoice");
        // SAFETY: see above.
        unsafe { engine.destroy(ctx, id) };
    }
}
host_fn! {
    fn m_mask(this: u64, out: u64) -> u32 {
        if out == 0 {return POINTER;}
        let (engine, id) = voice_of!(this, "GetChannelMask");
        // SAFETY: see above.
        unsafe { write(out, with_voice!(engine, id, |v| speaker_mask(v.channels))) };
        OK
    }
}

// --- source voices ---

host_fn! {
    fn s_start(this: u64, _flags: u32, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "Start");
        engine.state().change(id, Change::Start, later);
        OK
    }
}
host_fn! {
    fn s_stop(this: u64, flags: u32, later: u32) -> u32 {
        /// `XAUDIO2_PLAY_TAILS`: the effects go on until nothing is heard.
        const PLAY_TAILS: u32 = 0x20;
        let (engine, id) = voice_of!(this, "Stop");
        engine.state().change(id, Change::Stop { tails: flags & PLAY_TAILS != 0 }, later);
        OK
    }
}

/// Something done to the queue of a source voice.
fn queue<R>(this: u64, method: &str, work: impl FnOnce(&mut Source, bool) -> R) -> R {
    // SAFETY: see above.
    let (engine, id) = unsafe { Engine::find(this, method) };
    let mut state = engine.state();
    match state.voice(id).map(|v| (v.running, v.source.as_mut())) {
        Some((running, Some(source))) => work(source, running),
        _ => loud_stop(&format!("{method} on a voice that is no source")),
    }
}

host_fn! {
    fn s_submit(this: u64, buffer: u64, _packets: u64) -> u32 {
        if buffer == 0 {
            return INVALID_CALL;
        }
        // SAFETY: see above.
        let desc: BufferDesc = unsafe { read(buffer) };
        let good = queue(this, "IXAudio2SourceVoice::SubmitSourceBuffer", |s, _| s.submit(&desc));
        if good { OK } else { INVALID_CALL }
    }
}
host_fn! {
    fn s_flush(this: u64) -> u32 {
        queue(this, "IXAudio2SourceVoice::FlushSourceBuffers", Source::flush);
        OK
    }
}
host_fn! {
    /// Makes the last buffer the end of a stream.
    fn s_discontinuity(this: u64) -> u32 {
        queue(this, "IXAudio2SourceVoice::Discontinuity", |s, _| s.end_stream());
        OK
    }
}
host_fn! {
    fn s_exit_loop(this: u64, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "ExitLoop");
        engine.state().change(id, Change::ExitLoop, later);
        OK
    }
}
host_fn! {
    fn s_state(this: u64, out: u64, flags: u32) {
        if out == 0 {return;}
        /// `XAUDIO2_VOICE_NOSAMPLESPLAYED`.
        const NO_COUNT: u32 = 0x100;
        #[repr(C, packed)]
        #[derive(Clone, Copy)]
        struct VoiceState {
            context: u64,
            queued: u32,
            played: u64,
        }
        let state = queue(this, "IXAudio2SourceVoice::GetState", |s, _| VoiceState {
            context: s.current_context(),
            queued: s.queued() as u32,
            played: if flags & NO_COUNT != 0 { 0 } else { s.played },
        });
        // SAFETY: see above.
        unsafe { write(out, state) };
    }
}
host_fn! {
    fn s_set_ratio(this: u64, ratio: f32, later: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetFrequencyRatio");
        let fixed = with_voice!(engine, id, |v| v.flags & NO_PITCH != 0);
        if fixed || !(1.0 / 1024.0..=1024.0).contains(&ratio) {
            return INVALID_CALL;
        }
        engine.state().change(id, Change::Ratio(ratio), later);
        OK
    }
}
host_fn! {
    fn s_get_ratio(this: u64, out: u64) {
        if out == 0 {return;}
        let (engine, id) = voice_of!(this, "GetFrequencyRatio");
        // SAFETY: see above.
        unsafe { write(out, with_voice!(engine, id, |v| v.ratio)) };
    }
}
host_fn! {
    fn s_set_rate(this: u64, rate: u32) -> u32 {
        let (engine, id) = voice_of!(this, "SetSourceSampleRate");
        with_voice!(engine, id, |v| {
            let empty = v.source.as_ref().is_some_and(|s| s.queued() == 0);
            if !empty || !(1000..=200_000).contains(&rate) {
                return INVALID_CALL;
            }
            v.rate = rate;
            OK
        })
    }
}

const _: () =
    assert!((SOURCE.len() * 8) as u64 <= TABLE_BYTES && SOURCE.len() == 29 && ENGINE.len() == 13);
