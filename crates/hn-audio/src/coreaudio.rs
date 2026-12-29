//! The few calls of Apple's Audio Unit interface that playing sound takes.
//!
//! One unit pulls from one [`Ring`]. [`Kind::Speakers`] is the Mac's current output device; macOS moves it along when
//! headphones come or go. While [`device::wanted`] names a device, it is that one, and stays there. [`Kind::Offline`] is Apple's unit without a device: it goes through the same code and
//! formats, but only when asked, and nothing can be heard.
use crate::{clock, device, ring::Ring};
use hn_abi::{HostError, HostResult};
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
};

type OSStatus = i32;
type AudioUnit = *mut c_void;

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

#[repr(C)]
struct ComponentDescription {
    kind: u32,
    sub_type: u32,
    manufacturer: u32,
    flags: u32,
    flags_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct StreamFormat {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_a_packet: u32,
    frames_a_packet: u32,
    bytes_a_frame: u32,
    channels: u32,
    bits_a_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct TimeStamp {
    sample: f64,
    host: u64,
    rate_scalar: f64,
    word_clock: u64,
    smpte: [u32; 6],
    flags: u32,
    reserved: u32,
}
const HOST_TIME_VALID: u32 = 2;
const SAMPLE_TIME_VALID: u32 = 1;

const _: () = {
    assert!(size_of::<ComponentDescription>() == 20 && size_of::<StreamFormat>() == 40);
    assert!(size_of::<TimeStamp>() == 64);
    assert!(size_of::<BufferList>() == 24 && std::mem::offset_of!(BufferList, buffer) == 8);
};

type RenderFn = unsafe extern "C" fn(
    *mut c_void,
    *mut u32,
    *const TimeStamp,
    u32,
    u32,
    *mut BufferList,
) -> OSStatus;

/// `AudioBufferList` with one buffer: a count, then the buffer on an 8-byte line.
#[repr(C)]
struct BufferList {
    count: u32,
    buffer: Buffer,
}
#[repr(C)]
struct Buffer {
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

#[repr(C)]
struct RenderCallback {
    call: RenderFn,
    context: *mut c_void,
}

type ListenerFn = unsafe extern "C" fn(*mut c_void, AudioUnit, u32, u32, u32);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(after: *mut c_void, what: *const ComponentDescription)
    -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, out: *mut AudioUnit) -> OSStatus;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> OSStatus;
    fn AudioUnitInitialize(unit: AudioUnit) -> OSStatus;
    fn AudioUnitUninitialize(unit: AudioUnit) -> OSStatus;
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> OSStatus;
    fn AudioUnitGetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioUnitAddPropertyListener(
        unit: AudioUnit,
        property: u32,
        listener: ListenerFn,
        context: *mut c_void,
    ) -> OSStatus;
    fn AudioUnitRemovePropertyListenerWithUserData(
        unit: AudioUnit,
        property: u32,
        listener: ListenerFn,
        context: *mut c_void,
    ) -> OSStatus;
    fn AudioUnitRender(
        unit: AudioUnit,
        flags: *mut u32,
        at: *const TimeStamp,
        bus: u32,
        frames: u32,
        into: *mut BufferList,
    ) -> OSStatus;
    fn AudioOutputUnitStart(unit: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStop(unit: AudioUnit) -> OSStatus;
}
#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioConvertHostTimeToNanos(host: u64) -> u64;
}

const STREAM_FORMAT: u32 = 8;
const MOST_FRAMES: u32 = 14;
const RENDER_CALLBACK: u32 = 23;
/// `kAudioDevicePropertyBufferFrameSize`, which the output unit passes on to its device.
const DEVICE_BUFFER: u32 = code(b"fsiz");
/// `kAudioOutputUnitProperty_CurrentDevice`
const CURRENT_DEVICE: u32 = 2000;
const GLOBAL: u32 = 0;
const INPUT: u32 = 1;
const OUTPUT: u32 = 2;
/// Float, packed.
const FLOATS: u32 = 1 | 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Speakers,
    Offline,
}

/// What the callback needs. Its address stays the same for as long as the unit lives.
struct Source {
    ring: Arc<Ring>,
    channels: usize,
    device_changed: AtomicBool,
}

pub struct Unit {
    unit: AudioUnit,
    source: Box<Source>,
    kind: Kind,
    device: u32,
    listening: bool,
    started: bool,
    rendered: u64,
}
// SAFETY: Audio Units may be used from any thread; `Unit` has one owner.
unsafe impl Send for Unit {}

fn check(status: OSStatus, what: &str) -> HostResult<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(HostError(format!("Core Audio: {what} failed ({status})")))
    }
}

fn float_format(rate: u32, channels: usize) -> StreamFormat {
    let channels = channels as u32;
    StreamFormat {
        rate: f64::from(rate),
        format: code(b"lpcm"),
        flags: FLOATS,
        bytes_a_packet: 4 * channels,
        frames_a_packet: 1,
        bytes_a_frame: 4 * channels,
        channels,
        bits_a_channel: 32,
        reserved: 0,
    }
}

/// The output device as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub channels: usize,
    /// Frames it asks for at a time.
    pub pull: u32,
}

/// Makes an output on the Mac's speakers. If the device that this app has chosen does not take it, the next one does.
pub fn on_speakers<T>(open: impl Fn(Fresh) -> HostResult<T>) -> HostResult<T> {
    loop {
        let chosen = device::wanted();
        match Fresh::new(Kind::Speakers).and_then(&open) {
            Err(_) if chosen != 0 => device::refuse(chosen),
            done => return done,
        }
    }
}

/// A unit that is made but not yet connected or started.
pub struct Fresh {
    unit: AudioUnit,
    kind: Kind,
    /// What [`device::wanted`] said.
    device: u32,
}

impl Drop for Fresh {
    fn drop(&mut self) {
        if !self.unit.is_null() {
            // SAFETY: made in `new`, and nobody else has it.
            unsafe { AudioComponentInstanceDispose(self.unit) };
        }
    }
}

impl Fresh {
    pub fn new(kind: Kind) -> HostResult<Self> {
        let device = match kind {
            Kind::Speakers => device::wanted(),
            Kind::Offline => 0,
        };
        let what = ComponentDescription {
            kind: code(b"auou"),
            sub_type: code(match kind {
                Kind::Speakers if device != 0 => b"ahal",
                Kind::Speakers => b"def ",
                Kind::Offline => b"genr",
            }),
            manufacturer: code(b"appl"),
            flags: 0,
            flags_mask: 0,
        };
        let mut unit = null_mut();
        // SAFETY: a valid description and a place for the result.
        unsafe {
            let component = AudioComponentFindNext(null_mut(), &what);
            if component.is_null() {
                return Err(HostError("this Mac has no sound output unit".into()));
            }
            check(
                AudioComponentInstanceNew(component, &mut unit),
                "making the output",
            )?;
        }
        let this = Self { unit, kind, device };
        if device != 0 {
            this.set(CURRENT_DEVICE, GLOBAL, &device, "choosing the output")?;
        }
        Ok(this)
    }

    fn get<T: Default>(&self, property: u32, scope: u32) -> HostResult<T> {
        let mut value = T::default();
        let mut size = size_of::<T>() as u32;
        // SAFETY: the size is that of `value`, and every `T` used here is plain numbers.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                property,
                scope,
                0,
                (&raw mut value).cast(),
                &mut size,
            )
        };
        check(status, "asking about the output")?;
        Ok(value)
    }

    fn set<T>(&self, property: u32, scope: u32, value: &T, what: &str) -> HostResult<()> {
        let (data, size) = ((&raw const *value).cast(), size_of::<T>() as u32);
        // SAFETY: a valid value of the size given.
        check(
            unsafe { AudioUnitSetProperty(self.unit, property, scope, 0, data, size) },
            what,
        )
    }

    pub fn device(&self) -> HostResult<Device> {
        if self.kind == Kind::Offline {
            return Ok(Device {
                channels: 2,
                pull: 512,
            });
        }
        let format: StreamFormat = self.get(STREAM_FORMAT, OUTPUT)?;
        if format.channels == 0 {
            return Err(HostError("this Mac has no sound output right now".into()));
        }
        Ok(Device {
            channels: format.channels as usize,
            pull: self.get(DEVICE_BUFFER, GLOBAL).unwrap_or(512),
        })
    }

    /// Connects the unit to `ring` with `channels` a frame, and starts it if it has a device.
    pub fn connect(mut self, ring: Arc<Ring>, channels: usize) -> HostResult<Unit> {
        let format = float_format(ring.rate(), channels);
        self.set(STREAM_FORMAT, INPUT, &format, "setting the format")?;
        if self.kind == Kind::Offline {
            self.set(STREAM_FORMAT, OUTPUT, &format, "setting the format")?;
            self.set(MOST_FRAMES, GLOBAL, &4096u32, "setting the size")?;
        }
        let source = Box::new(Source {
            ring,
            channels,
            device_changed: AtomicBool::new(false),
        });
        let context = (&raw const *source).cast_mut().cast();
        let callback = RenderCallback {
            call: render,
            context,
        };
        self.set(RENDER_CALLBACK, INPUT, &callback, "connecting the mixer")?;
        let unit = self.unit;
        // From here on `Unit` ends it.
        self.unit = null_mut();
        let mut unit = Unit {
            unit,
            source,
            kind: self.kind,
            device: self.device,
            listening: false,
            started: false,
            rendered: 0,
        };
        // SAFETY: a live unit; `context` lives in the box until the unit is gone.
        unsafe {
            check(AudioUnitInitialize(unit.unit), "opening the output")?;
            if unit.kind == Kind::Speakers {
                let listen =
                    AudioUnitAddPropertyListener(unit.unit, STREAM_FORMAT, changed, context);
                check(listen, "watching the output")?;
                unit.listening = true;
                check(AudioOutputUnitStart(unit.unit), "starting the output")?;
                unit.started = true;
            }
        }
        Ok(unit)
    }
}

impl Unit {
    /// True once after the device or its format changed.
    pub fn take_device_changed(&self) -> bool {
        self.source.device_changed.swap(false, AcqRel)
    }

    /// Sound belongs to another device than when this was opened.
    pub fn is_elsewhere(&self) -> bool {
        self.kind == Kind::Speakers && self.device != device::wanted()
    }

    /// The device this app has chosen, 0 for the Mac's own.
    pub fn chosen(&self) -> u32 {
        self.device
    }

    /// [`Kind::Offline`] only: the next `frames` as Apple's unit gives them out.
    pub fn pull(&mut self, frames: usize) -> HostResult<Vec<f32>> {
        assert_eq!(
            self.kind,
            Kind::Offline,
            "the device asks for its own sound"
        );
        let channels = self.source.channels;
        let mut out = vec![9.0f32; frames * channels];
        let mut list = BufferList {
            count: 1,
            buffer: Buffer {
                channels: channels as u32,
                bytes: size_of_val(&out[..]) as u32,
                data: out.as_mut_ptr().cast(),
            },
        };
        let at = TimeStamp {
            sample: self.rendered as f64,
            host: 0,
            rate_scalar: 0.0,
            word_clock: 0,
            smpte: [0; 6],
            flags: SAMPLE_TIME_VALID,
            reserved: 0,
        };
        // SAFETY: a list with one buffer of the size given.
        let status =
            unsafe { AudioUnitRender(self.unit, &mut 0, &at, 0, frames as u32, &mut list) };
        check(status, "rendering offline")?;
        self.rendered += frames as u64;
        if !std::ptr::eq(list.buffer.data.cast(), out.as_ptr()) {
            // The unit may answer with a buffer of its own.
            // SAFETY: it holds as many samples, until the next call.
            out.copy_from_slice(unsafe {
                std::slice::from_raw_parts(list.buffer.data.cast(), frames * channels)
            });
        }
        Ok(out)
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: a live unit that nobody else has. Stopping waits for a callback that is running, so `source`, which
        // goes after this, is not in use any more.
        unsafe {
            if self.started {
                AudioOutputUnitStop(self.unit);
            }
            if self.listening {
                AudioUnitRemovePropertyListenerWithUserData(
                    self.unit,
                    STREAM_FORMAT,
                    changed,
                    (&raw const *self.source).cast_mut().cast(),
                );
            }
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
        }
    }
}

/// Called by Core Audio on its own thread. It only copies.
unsafe extern "C" fn render(
    context: *mut c_void,
    _flags: *mut u32,
    at: *const TimeStamp,
    _bus: u32,
    frames: u32,
    buffers: *mut BufferList,
) -> OSStatus {
    // SAFETY: `context` is the `Source` that `connect` gave, and the other two are Core Audio's own, with the format
    // that was agreed: one buffer, `channels` floats a frame.
    unsafe {
        if context.is_null() || buffers.is_null() || (*buffers).count != 1 {
            return 0;
        }
        let source = &*context.cast::<Source>();
        let buffer = &(*buffers).buffer;
        let data = buffer.data.cast::<f32>();
        let samples = frames as usize * source.channels;
        if samples == 0
            || data.is_null()
            || !data.is_aligned()
            || buffer.channels as usize != source.channels
            || samples > buffer.bytes as usize / size_of::<f32>()
        {
            return 0;
        }
        let out = std::slice::from_raw_parts_mut(data, samples);
        let moment = if !at.is_null() && (*at).flags & HOST_TIME_VALID != 0 {
            AudioConvertHostTimeToNanos((*at).host)
        } else {
            clock::now()
        };
        source.ring.render_output(out, source.channels, moment);
    }
    0
}

unsafe extern "C" fn changed(context: *mut c_void, _: AudioUnit, _: u32, scope: u32, _: u32) {
    if scope == OUTPUT {
        // SAFETY: as in `render`.
        unsafe {
            (*context.cast::<Source>())
                .device_changed
                .store(true, Release)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Stats;

    /// Nothing here opens a device.
    #[test]
    fn apples_offline_unit_gives_back_what_was_mixed() {
        let ring = Arc::new(Ring::new(6, 48_000, 0, Arc::new(Stats::default())));
        let sample = |i: usize| (i as f32 * 0.05).sin() * 0.4;
        let frames: Vec<f32> = (0..4800)
            .flat_map(|i| [sample(i), -sample(i), 0.0, 0.0, 0.0, 0.0])
            .collect();
        assert!(ring.push(&frames));
        let fresh = Fresh::new(Kind::Offline).unwrap();
        assert_eq!(fresh.device().unwrap().channels, 2);
        let mut unit = fresh.connect(ring.clone(), 2).unwrap();
        let mut heard = Vec::new();
        for _ in 0..9 {
            heard.extend(unit.pull(512).unwrap());
        }
        for (i, pair) in heard.chunks(2).enumerate() {
            assert!((pair[0] - sample(i)).abs() < 1e-6 && (pair[1] + sample(i)).abs() < 1e-6);
        }
        assert_eq!(ring.waiting(), 4800 - 9 * 512);
        assert!(!unit.take_device_changed());
    }
}

#[test]
fn invalid_buffer_lists_are_ignored_before_touching_samples() {
    let source = Source {
        ring: Arc::new(Ring::new(2, 48000, 0, Arc::default())),
        channels: 2,
        device_changed: AtomicBool::new(false),
    };
    source.ring.push(&[0.5; 8]);
    let call = |buffers| unsafe {
        render(
            (&raw const source).cast_mut().cast(),
            null_mut(),
            std::ptr::null(),
            0,
            4,
            buffers,
        )
    };
    let mut data = [7.0f32; 8];
    let mut list = BufferList {
        count: 0,
        buffer: Buffer {
            channels: 2,
            bytes: 32,
            data: data.as_mut_ptr().cast(),
        },
    };
    call(null_mut());
    call(&raw mut list);
    list.count = 1;
    list.buffer.bytes = 31;
    call(&raw mut list);
    list.buffer.bytes = 32;
    list.buffer.data = null_mut();
    call(&raw mut list);
    assert_eq!(data, [7.; 8]);
    assert_eq!(source.ring.waiting(), 4);
}
