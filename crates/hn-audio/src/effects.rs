//! A voice's effect chain: the game's own effect objects (`IXAPO`), which is where the converted Waves files run, and
//! the one effect XAudio2 has built in that Halo 3 uses, the reverb.
use crate::{
    AudioServices, clock,
    com::{self, hresult},
    dsp::speaker_mask,
    guest::{method, read, with_locals, write},
    report::lock,
    reverb::{self, Reverb, Settings},
    source::SUBTYPE_TAIL,
};
use hn_abi::{GuestCtx, call_guest, loud_stop};
use std::sync::{Arc, Mutex};

/// The most channels an effect may have here, and the most frames of a pass (200 kHz).
pub const MOST_CHANNELS: usize = 8;
pub const MOST_FRAMES: usize = 2000;
/// Bytes of one piece of sound handed to an effect.
pub const SOUND_BYTES: u64 = (MOST_CHANNELS * MOST_FRAMES * 4) as u64;

/// The methods of `IXAPO` that are called here, and of `IXAPOParameters`.
const QUERY: (u64, &str) = (0, "IUnknown::QueryInterface");
const RELEASE: (u64, &str) = (2, "IUnknown::Release");
const PROPERTIES: (u64, &str) = (3, "IXAPO::GetRegistrationProperties");
const LOCK: (u64, &str) = (8, "IXAPO::LockForProcess");
const UNLOCK: (u64, &str) = (9, "IXAPO::UnlockForProcess");
const PROCESS: (u64, &str) = (10, "IXAPO::Process");
const SET: (u64, &str) = (3, "IXAPOParameters::SetParameters");
const GET: (u64, &str) = (4, "IXAPOParameters::GetParameters");

pub(crate) const IID_IXAPO: [u8; 16] = [
    0x84, 0xb9, 0x10, 0xa4, 0x39, 0x98, 0x19, 0x48, 0xa0, 0xbe, 0x28, 0x56, 0xae, 0x6b, 0x3a, 0xdb,
];
const IID_IXAPO_PARAMETERS: [u8; 16] = [
    0x66, 0x5c, 0xd9, 0x26, 0xf2, 0x80, 0x9a, 0x49, 0xad, 0x54, 0x5a, 0xe7, 0xf0, 0x1c, 0x6d, 0x98,
];
/// Place of the flags in `XAPO_REGISTRATION_PROPERTIES`, and the two that allow one buffer for both sides.
const FLAGS: u64 = 0x418;
const IN_PLACE: u32 = 0x10 | 0x20;

/// `XAUDIO2_EFFECT_DESCRIPTOR`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(crate) struct EffectDesc {
    pub object: u64,
    pub enabled: u32,
    pub channels: u32,
}

/// `XAPO_PROCESS_BUFFER_PARAMETERS`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Sound {
    buffer: u64,
    /// 0 silent, 1 valid.
    valid: u32,
    frames: u32,
}

#[derive(Debug)]
pub(crate) enum Kind {
    /// Its `IXAPO`, its `IXAPOParameters` or 0, and whether it may work in one buffer.
    Game {
        object: u64,
        parameters: u64,
        in_place: bool,
    },
    Reverb {
        object: u64,
        reverb: Arc<Mutex<Reverb>>,
    },
}

#[derive(Debug)]
pub(crate) struct Effect {
    pub kind: Kind,
    pub from: usize,
    pub to: usize,
    pub enabled: bool,
    /// Settings that wait for the next pass. An effect gets them on the mixer's thread, between two pieces of sound,
    /// as XAudio2 promises, so it needs no lock.
    pub waiting: Vec<Vec<u8>>,
}

/// Room that a call into an effect needs on the game stack.
const LOCALS: usize = 256;

fn failed(hr: u64) -> bool {
    hr as u32 & 0x8000_0000 != 0
}

/// `WAVEFORMATEXTENSIBLE` for float sound.
fn float_format(channels: usize, rate: u32) -> [u8; 40] {
    let mut f = [0; 40];
    let mut put = |at: usize, bytes: &[u8]| f[at..at + bytes.len()].copy_from_slice(bytes);
    let frame = 4 * channels as u32;
    put(0, &0xfffeu16.to_le_bytes());
    put(2, &(channels as u16).to_le_bytes());
    put(4, &rate.to_le_bytes());
    put(8, &(rate * frame).to_le_bytes());
    put(12, &(frame as u16).to_le_bytes());
    put(14, &32u16.to_le_bytes());
    put(16, &22u16.to_le_bytes());
    put(18, &32u16.to_le_bytes());
    put(20, &speaker_mask(channels).to_le_bytes());
    put(24, &3u32.to_le_bytes());
    put(28, &SUBTYPE_TAIL);
    f
}

impl Effect {
    /// Takes an effect of the game into a voice: `from` channels at `rate`.
    ///
    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and `desc.object` is an object of the game or of ours.
    pub unsafe fn new(
        services: &AudioServices,
        ctx: *mut GuestCtx,
        desc: EffectDesc,
        from: usize,
        rate: u32,
    ) -> Result<Self, u32> {
        let (object, to) = (desc.object, desc.channels as usize);
        if object == 0 || to == 0 {
            return Err(hresult::INVALID_CALL);
        }
        if to > MOST_CHANNELS {
            loud_stop("XAudio2: an effect with more than 8 channels");
        }
        let effect = |kind| Self {
            kind,
            from,
            to,
            enabled: desc.enabled != 0,
            waiting: Vec::new(),
        };
        // SAFETY: the caller's promise.
        if let Some(reverb) = unsafe { com::reverb_at(services, object) } {
            if !Reverb::takes(from, to, rate) {
                return Err(hresult::FORMAT_UNSUPPORTED);
            }
            let mut inner = lock(&reverb);
            *inner = Reverb::new(rate);
            drop(inner);
            // SAFETY: it is one of ours.
            unsafe { com::reverb_add_ref(object) };
            return Ok(effect(Kind::Reverb { object, reverb }));
        }
        let call = |ctx, object, slot, args: &[u64]| {
            // SAFETY: the caller's promise.
            unsafe { method(services, ctx, object, slot, args) }
        };
        // SAFETY: the caller's promise. The places below are apart and inside LOCALS.
        unsafe {
            with_locals(ctx, LOCALS, |ctx, at| {
                let (id, out) = (at, at + 16);
                let query = |wanted: [u8; 16]| {
                    write(id, wanted);
                    write(out, 0u64);
                    if failed(call(ctx, object, QUERY, &[id, out])) {
                        0
                    } else {
                        read::<u64>(out)
                    }
                };
                let xapo = query(IID_IXAPO);
                if xapo == 0 {
                    return Err(hresult::XAPO_CREATION_FAILED);
                }
                let parameters = query(IID_IXAPO_PARAMETERS);
                let in_place = from == to && flags(services, ctx, xapo, out) & IN_PLACE != 0;
                let (input, output) = (at + 32, at + 48);
                let (format_in, format_out) = (at + 64, at + 112);
                write(format_in, float_format(from, rate));
                write(format_out, float_format(to, rate));
                // XAPO_LOCKFORPROCESS_BUFFER_PARAMETERS: a format and the most frames there will be. 12 bytes.
                for (place, format) in [(input, format_in), (output, format_out)] {
                    write(place, format);
                    write(place + 8, rate / crate::report::PASSES_A_SECOND);
                }
                let hr = call(ctx, xapo, LOCK, &[1, input, 1, output]);
                if failed(hr) {
                    if parameters != 0 {
                        call(ctx, parameters, RELEASE, &[]);
                    }
                    call(ctx, xapo, RELEASE, &[]);
                    return Err(hr as u32);
                }
                Ok(effect(Kind::Game {
                    object: xapo,
                    parameters,
                    in_place,
                }))
            })
        }
    }

    /// Lets the effect go. For the voice that has it, on any game thread.
    ///
    /// # Safety
    /// As for [`new`](Self::new), and the mixer is not in it.
    pub unsafe fn release(self, services: &AudioServices, ctx: *mut GuestCtx) {
        // SAFETY: the caller's promise.
        unsafe {
            match self.kind {
                Kind::Reverb { object, .. } => {
                    com::reverb_release(services, object);
                }
                Kind::Game {
                    object, parameters, ..
                } => {
                    method(services, ctx, object, UNLOCK, &[]);
                    if parameters != 0 {
                        method(services, ctx, parameters, RELEASE, &[]);
                    }
                    method(services, ctx, object, RELEASE, &[]);
                }
            }
        }
    }

    /// Checks settings from the game and copies them, for `waiting`.
    ///
    /// # Safety
    /// `bytes` bytes at `at`.
    pub unsafe fn settings(&self, at: u64, bytes: u32) -> Result<Vec<u8>, u32> {
        if at == 0 || bytes == 0 {
            return Err(hresult::INVALID_CALL);
        }
        match self.kind {
            Kind::Game { parameters: 0, .. } => return Err(hresult::INVALID_CALL),
            Kind::Reverb { .. } => {
                // SAFETY: the caller's promise, and the size is looked at first.
                let good = bytes as usize == reverb::PARAMETER_BYTES
                    && unsafe { Settings::read(at) }.is_some();
                if !good {
                    return Err(hresult::INVALID_ARGUMENT);
                }
            }
            Kind::Game { .. } => {}
        }
        // SAFETY: the caller's promise.
        Ok(unsafe { std::slice::from_raw_parts(at as *const u8, bytes as usize) }.to_vec())
    }
}

/// `XAPO_REGISTRATION_PROPERTIES::Flags`. The object makes the structure with `CoTaskMemAlloc`, so it is freed so.
///
/// # Safety
/// As for [`Effect::new`]; 8 bytes at `out`.
unsafe fn flags(services: &AudioServices, ctx: *mut GuestCtx, xapo: u64, out: u64) -> u32 {
    // SAFETY: the caller's promise.
    unsafe {
        write(out, 0u64);
        let hr = method(services, ctx, xapo, PROPERTIES, &[out]);
        let properties: u64 = read(out);
        if failed(hr) || properties == 0 {
            return 0;
        }
        let flags = read(properties + FLAGS);
        match services.windows.function("ole32.dll", "CoTaskMemFree") {
            Some(free) => call_guest(ctx, free.call, &[properties]),
            None => loud_stop("XAudio2: ole32.dll!CoTaskMemFree is missing"),
        };
        flags
    }
}

/// One call of a game effect, taken out of its voice so that nothing is locked while game code runs.
pub(crate) struct GameEffect {
    pub object: u64,
    pub parameters: u64,
    pub in_place: bool,
    pub enabled: bool,
    pub from: usize,
    pub to: usize,
    pub waiting: Vec<Vec<u8>>,
}

impl GameEffect {
    /// Gives the effect its settings and then one pass of sound, which it answers in `sound`. `buffers` are two places
    /// of [`SOUND_BYTES`] in game memory. Gives back whether the answer is silence, and the nanoseconds it took.
    ///
    /// # Safety
    /// `ctx` is the mixer's own, the thread holds the turn, and the effect is locked for these channels.
    pub unsafe fn process(
        &self,
        services: &AudioServices,
        ctx: *mut GuestCtx,
        buffers: [u64; 2],
        sound: &mut Vec<f32>,
        silent: bool,
    ) -> (bool, u64) {
        let frames = sound.len() / self.from;
        let [input, output] = [buffers[0], buffers[usize::from(!self.in_place)]];
        // SAFETY: the caller's promise. `sound` is no larger than SOUND_BYTES: 8 channels at 200 kHz.
        unsafe {
            for settings in &self.waiting {
                with_locals(ctx, settings.len(), |ctx, at| {
                    (at as *mut u8).copy_from_nonoverlapping(settings.as_ptr(), settings.len());
                    method(
                        services,
                        ctx,
                        self.parameters,
                        SET,
                        &[at, settings.len() as u64],
                    );
                });
            }
            (input as *mut f32).copy_from_nonoverlapping(sound.as_ptr(), sound.len());
            let samples = frames * self.to;
            if !self.in_place {
                (output as *mut f32).write_bytes(0, samples);
            }
            let began = clock::now();
            let answer: Sound = with_locals(ctx, 2 * size_of::<Sound>(), |ctx, at| {
                let piece = |buffer, valid| Sound {
                    buffer,
                    valid,
                    frames: frames as u32,
                };
                write(at, piece(input, u32::from(!silent)));
                write(at + 16, piece(output, 1));
                method(
                    services,
                    ctx,
                    self.object,
                    PROCESS,
                    &[1, at, 1, at + 16, self.enabled.into()],
                );
                read(at + 16)
            });
            let took = clock::now() - began;
            sound.clear();
            sound.extend_from_slice(std::slice::from_raw_parts(output as *const f32, samples));
            if answer.valid == 0 {
                sound.fill(0.0);
            }
            mend(sound);
            (answer.valid == 0, took)
        }
    }
}

/// A sample that is no number would stay in the reverb, and silence all that goes through it, for the rest of the match.
/// Only an effect of the game can bring one, through a fault in its conversion: so it is counted for the log.
fn mend(sound: &mut [f32]) {
    // 0 for every number there is, and no number as soon as one sample is none.
    if sound.iter().map(|s| s * 0.0).sum::<f32>() == 0.0 {
        return;
    }
    crate::report::NOT_NUMBERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for sample in sound.iter_mut().filter(|s| !s.is_finite()) {
        *sample = 0.0;
    }
}
#[test]
fn a_sample_that_is_no_number_does_not_leave_an_effect() {
    let count = || crate::report::NOT_NUMBERS.load(std::sync::atomic::Ordering::Relaxed);
    let mut sound = [0.5, -2.0, 1e38, 0.0];
    mend(&mut sound);
    assert_eq!((sound, count()), ([0.5, -2.0, 1e38, 0.0], 0));
    let mut sound = [0.5, f32::NAN, f32::INFINITY, -0.25, f32::NEG_INFINITY];
    mend(&mut sound);
    assert_eq!((sound, count()), ([0.5, 0.0, 0.0, -0.25, 0.0], 1));
}

/// `GetEffectParameters` for an effect of the game.
///
/// # Safety
/// As for [`Effect::new`]; `bytes` bytes at `at`.
pub(crate) unsafe fn get_parameters(
    services: &AudioServices,
    ctx: *mut GuestCtx,
    parameters: u64,
    at: u64,
    bytes: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { method(services, ctx, parameters, GET, &[at, bytes.into()]) };
}
