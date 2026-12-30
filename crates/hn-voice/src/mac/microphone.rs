//! The Mac's own microphone, by Core Audio. No other one, whatever the Mac's setting is: a Bluetooth headset changes to a
//! worse sound when its microphone opens, and an iPhone would light up in somebody's pocket.
use super::ring::Ring;
use crate::Why;
use std::{
    ffi::c_void,
    mem::offset_of,
    ptr::{null, null_mut},
    sync::atomic::Ordering::*,
};

type OSStatus = i32;
type ProcId = *mut c_void;

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}
#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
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
/// `AudioBufferList`. More buffers than one follow it in memory; only the first is read.
#[repr(C)]
struct BufferList {
    count: u32,
    first: Buffer,
}
/// `AudioBuffer`. The pointer in it puts all of it on an 8-byte line, so it must stay a structure of its own.
#[repr(C)]
struct Buffer {
    channels: u32,
    bytes: u32,
    data: *const f32,
}
// As in `CoreAudioBaseTypes.h`.
const _: () = {
    assert!(size_of::<StreamFormat>() == 40 && size_of::<BufferList>() == 24);
    assert!(offset_of!(BufferList, first.channels) == 8);
    assert!(offset_of!(BufferList, first.bytes) == 12);
    assert!(offset_of!(BufferList, first.data) == 16);
};

type IoProc = unsafe extern "C" fn(
    u32,
    *const c_void,
    *const BufferList,
    *const c_void,
    *mut c_void,
    *const c_void,
    *mut c_void,
) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn AudioDeviceCreateIOProcID(
        device: u32,
        call: IoProc,
        context: *mut c_void,
        id: *mut ProcId,
    ) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(device: u32, id: ProcId) -> OSStatus;
    fn AudioDeviceStart(device: u32, id: ProcId) -> OSStatus;
    fn AudioDeviceStop(device: u32, id: ProcId) -> OSStatus;
}
const SYSTEM: u32 = 1;
const GLOBAL: u32 = code(b"glob");
const INPUT: u32 = code(b"inpt");

/// Numbers only: `T` is `u32` or [`StreamFormat`], for which any bytes are a value.
fn read<T: Copy + Default>(object: u32, selector: &[u8; 4], scope: u32) -> Vec<T> {
    let address = Address {
        selector: code(selector),
        scope,
        element: 0,
    };
    let mut size = 0;
    // SAFETY: the header's signature; reading a property asks nobody and opens nothing.
    let found = unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, null(), &mut size) };
    if found != 0 || size == 0 {
        return Vec::new();
    }
    let mut all = vec![T::default(); size as usize / size_of::<T>()];
    size = (all.len() * size_of::<T>()) as u32;
    let into = all.as_mut_ptr().cast();
    // SAFETY: the same, with room for `size` bytes.
    let got = unsafe { AudioObjectGetPropertyData(object, &address, 0, null(), &mut size, into) };
    all.truncate(if got == 0 {
        size as usize / size_of::<T>()
    } else {
        0
    });
    all
}

/// One that can listen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Device {
    id: u32,
    /// `kAudioDevicePropertyTransportType`
    way: u32,
    /// `kAudioDevicePropertyDataSource`: `imic` is inside the Mac, `emic` is on its headphone jack.
    source: Option<u32>,
}
fn devices() -> Vec<Device> {
    let all: Vec<u32> = read(SYSTEM, b"dev#", GLOBAL);
    all.into_iter()
        .filter(|&id| !read::<u32>(id, b"stm#", INPUT).is_empty())
        .map(|id| Device {
            id,
            way: read(id, b"tran", GLOBAL).first().copied().unwrap_or(0),
            source: read(id, b"ssrc", INPUT).first().copied(),
        })
        .collect()
}
/// Only what says "built in" counts, and not everything that is no headset and no iPhone: macOS gets new kinds.
fn choose(all: &[Device]) -> Option<u32> {
    let own = |d: &&Device| d.way == code(b"bltn") && d.source.is_none_or(|s| s == code(b"imic"));
    all.iter().find(own).map(|d| d.id)
}
pub(crate) fn own() -> Option<u32> {
    choose(&devices())
}

#[derive(Default)]
pub(crate) struct Microphone {
    /// Never freed: Core Audio may be inside its last call when the microphone is closed. One for each `Voice` that listens.
    ring: Option<&'static Ring>,
    running: Option<(u32, ProcId)>,
    rate: f64,
}
impl Microphone {
    /// Only after the player has allowed it.
    pub fn open(&mut self) -> Result<(), Why> {
        self.close();
        let device = own().ok_or(Why::NoMicrophone)?;
        let stream = *read::<u32>(device, b"stm#", INPUT)
            .first()
            .ok_or(Why::NoMicrophone)?;
        let formats: Vec<StreamFormat> = read(stream, b"sfmt", GLOBAL);
        let format = formats.first().ok_or(Why::NoMicrophone)?;
        // Every device gives 32-bit floats in this computer's order, unless a program has taken it for itself.
        let (is_float, is_big_endian) = (format.flags & 1 != 0, format.flags & 2 != 0);
        let fits = format.format == code(b"lpcm") && format.bits_a_channel == 32;
        if !fits || !is_float || is_big_endian || !(8000.0..=192_000.0).contains(&format.rate) {
            return Err(Why::Broken);
        }
        self.rate = format.rate;
        let ring: &'static Ring = self
            .ring
            .get_or_insert_with(|| Box::leak(Box::new(Ring::new())));
        let context = std::ptr::from_ref(ring).cast_mut().cast();
        let mut id = null_mut();
        // SAFETY: `listen` has the header's signature, and `ring` stays for ever.
        if unsafe { AudioDeviceCreateIOProcID(device, listen, context, &mut id) } != 0 {
            return Err(Why::Broken);
        }
        self.running = Some((device, id));
        ring.open.store(true, Release);
        // SAFETY: made just now for this device.
        if unsafe { AudioDeviceStart(device, id) } != 0 {
            self.close();
            return Err(Why::Broken);
        }
        Ok(())
    }
    /// What has come stays to be taken.
    pub fn close(&mut self) {
        if let Some(ring) = self.ring {
            ring.open.store(false, Release);
        }
        if let Some((device, id)) = self.running.take() {
            // SAFETY: started and made by `open`, and ended once. A device that has gone gives an error, no more.
            unsafe {
                AudioDeviceStop(device, id);
                AudioDeviceDestroyIOProcID(device, id);
            }
        }
    }
    pub fn take(&self, into: &mut Vec<f32>) {
        if let Some(ring) = self.ring {
            ring.take(into);
        }
    }
    pub fn wipe(&self) {
        if let Some(ring) = self.ring {
            ring.wipe();
        }
    }
    pub fn rate(&self) -> f64 {
        self.rate
    }
}

/// On Core Audio's own thread: no lock, no memory, no waiting.
///
/// # Safety
/// Called by Core Audio with the context `open` gave it.
unsafe extern "C" fn listen(
    _device: u32,
    _now: *const c_void,
    input: *const BufferList,
    _input_time: *const c_void,
    _output: *mut c_void,
    _output_time: *const c_void,
    context: *mut c_void,
) -> OSStatus {
    // SAFETY: the ring is never freed; the list is valid during this call.
    let (ring, list) = unsafe { (&*context.cast::<Ring>(), input.as_ref()) };
    let first = list.filter(|l| l.count > 0).map(|l| &l.first);
    if let Some(first) = first.filter(|b| b.channels > 0 && !b.data.is_null()) {
        // SAFETY: `bytes` of 32-bit floats, as `open` has made sure.
        let all = unsafe { std::slice::from_raw_parts(first.data, first.bytes as usize / 4) };
        ring.put(all.iter().step_by(first.channels as usize).copied());
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{super::speech::Classes, *};
    use crate::ears::Ears;
    use objc2::{
        encode::{Encoding, RefEncode},
        msg_send,
        rc::{Allocated, Retained},
        runtime::{Bool, NSObject},
    };
    // SAFETY: how the compiler writes the type of Apple's `AudioBufferList *`. It says nothing about our own layout.
    unsafe impl RefEncode for BufferList {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct(
            "AudioBufferList",
            &[
                Encoding::UInt,
                Encoding::Array(
                    1,
                    &Encoding::Struct(
                        "AudioBuffer",
                        &[
                            Encoding::UInt,
                            Encoding::UInt,
                            Encoding::Pointer(&Encoding::Void),
                        ],
                    ),
                ),
            ],
        ));
    }
    /// A sound buffer of Apple's with these channels in it. Only memory: no microphone, no question.
    fn apples(c: &Classes, channels: &[Vec<f32>], interleaved: bool) -> Retained<NSObject> {
        const FLOAT32: usize = 1;
        let (count, frames) = (channels.len() as u32, channels[0].len() as u32);
        // SAFETY: the headers' signatures; Apple says where each sample goes, and there is room for `frames`.
        unsafe {
            let new: Allocated<NSObject> = msg_send![c.format, alloc];
            let format: Option<Retained<NSObject>> = msg_send![new, initWithCommonFormat: FLOAT32,
                sampleRate: 48_000.0_f64, channels: count, interleaved: Bool::new(interleaved)];
            let new: Allocated<NSObject> = msg_send![c.buffer, alloc];
            let buffer: Option<Retained<NSObject>> = msg_send![new,
                initWithPCMFormat: &*format.expect("a format"), frameCapacity: frames];
            let buffer = buffer.expect("a buffer");
            let (): () = msg_send![&*buffer, setFrameLength: frames];
            let stride: usize = msg_send![&*buffer, stride];
            let into: *const *mut f32 = msg_send![&*buffer, floatChannelData];
            for (n, channel) in channels.iter().enumerate() {
                for (i, s) in channel.iter().enumerate() {
                    *(*into.add(n)).add(i * stride) = *s;
                }
            }
            buffer
        }
    }
    /// The list is made by Apple, not by us: a wrong layout of ours cannot agree with itself here. Then on to the buffer that
    /// the recognizer gets.
    #[test]
    fn takes_what_apple_gives_and_passes_it_on() {
        let c = Classes::load().expect("the frameworks");
        let first: Vec<f32> = (1..=960).map(|i| (i as f32 * 0.13).sin() / 4.0).collect();
        let second: Vec<f32> = (1..=960).map(|i| 2.0 + i as f32).collect();
        let both = [first.clone(), second];
        for (what, channels, interleaved) in [
            ("mono", &both[..1], false),
            ("stereo, a buffer each", &both[..], false),
            ("stereo, in one buffer", &both[..], true),
        ] {
            let buffer = apples(&c, channels, interleaved);
            // SAFETY: the header's signature; the list lives as long as the buffer.
            let list: *const BufferList = unsafe { msg_send![&*buffer, audioBufferList] };
            let ring: &'static Ring = Box::leak(Box::new(Ring::new()));
            ring.open.store(true, Release);
            let context = std::ptr::from_ref(ring).cast_mut().cast();
            // SAFETY: all of them outlive the call.
            unsafe { listen(0, null(), list, null(), null_mut(), null(), context) };
            let microphone = Microphone {
                ring: Some(ring),
                running: None,
                rate: 48_000.0,
            };
            let mut got = Vec::new();
            microphone.take(&mut got);
            assert_eq!(got, first, "{what}");
            let mut ears = Ears::default();
            ears.hear(&got, microphone.rate());
            assert!(ears.alive && ears.level > 0.5, "{what}");
            let on = c.buffer(&got, microphone.rate()).expect("a buffer");
            // SAFETY: the headers' signatures; the buffer has as many frames as it says.
            let on = unsafe {
                let frames: u32 = msg_send![&*on, frameLength];
                let data: *const *mut f32 = msg_send![&*on, floatChannelData];
                std::slice::from_raw_parts(*data, frames as usize)
            };
            assert_eq!(on, first, "{what}");
        }
    }
    fn device(id: u32, way: &[u8; 4], source: Option<&[u8; 4]>) -> Device {
        Device {
            id,
            way: code(way),
            source: source.map(code),
        }
    }
    #[test]
    fn only_the_macs_own_microphone() {
        let iphone = Device {
            id: 1,
            way: 0,
            source: None,
        };
        let phone_by_cable = device(2, b"ccwd", None);
        let phone_by_air = device(3, b"ccwl", None);
        let airpods = device(4, b"blue", None);
        let camera = device(5, b"usb ", None);
        let jack = device(6, b"bltn", Some(b"emic"));
        let together = device(7, b"grup", None);
        let others = [
            iphone,
            phone_by_cable,
            phone_by_air,
            airpods,
            camera,
            jack,
            together,
        ];
        assert_eq!(choose(&others), None);
        for own in [device(8, b"bltn", Some(b"imic")), device(8, b"bltn", None)] {
            let mut all = others.to_vec();
            all.push(own);
            assert_eq!(choose(&all), Some(8));
        }
    }
    /// Reads what macOS says of its devices. Opens none.
    #[test]
    fn reads_the_list_of_this_mac() {
        let all = devices();
        let is_own = |id| all.iter().any(|d| d.id == id && d.way == code(b"bltn"));
        assert!(own().is_none_or(is_own));
        println!("own: {:?}, all: {all:?}", own());
    }
    /// The function Core Audio calls, with made-up buffers.
    #[test]
    fn takes_the_first_channel_and_nothing_when_closed() {
        let ring = Ring::new();
        let sound = [0.1_f32, 9.0, 0.2, 9.0];
        let list = BufferList {
            count: 1,
            first: Buffer {
                channels: 2,
                bytes: 16,
                data: sound.as_ptr(),
            },
        };
        let empty = BufferList {
            count: 1,
            first: Buffer {
                channels: 1,
                bytes: 16,
                data: null(),
            },
        };
        let call = |list: *const BufferList| {
            let context = std::ptr::from_ref(&ring).cast_mut().cast();
            // SAFETY: both outlive the call.
            unsafe { listen(0, null(), list, null(), null_mut(), null(), context) }
        };
        let mut got = Vec::new();
        call(&list);
        ring.take(&mut got);
        assert!(got.is_empty());
        ring.open.store(true, Release);
        for list in [&raw const list, &raw const empty, null()] {
            assert_eq!(call(list), 0);
        }
        ring.take(&mut got);
        assert_eq!(got, [0.1, 0.2]);
    }
}
