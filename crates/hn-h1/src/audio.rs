//! Both halo1 and fmodex import WinMM directly. Keep FMOD's mixer and feed its
//! interleaved PCM into hn-audio. Only the game thread touches WAVEHDRs.
//! The integration loop must call service() on its turn, including while loading.
use hn_abi::{HostFunction, HostResult, host_fn, host_table, services::AudioOutput};
use hn_audio::{
    coreaudio::{Fresh, Kind, Unit},
    ring::Ring,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
const HANDLE: u64 = 0x43450001;
const INVALID: u32 = 5;
const BAD_FORMAT: u32 = 32;
const PLAYING: u32 = 33;
const UNPREPARED: u32 = 34;
static OUTPUT: OnceLock<AudioOutput> = OnceLock::new();
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
pub fn configure(mode: AudioOutput) -> HostResult<()> {
    OUTPUT
        .set(mode)
        .map_err(|_| "CE audio already configured".to_string().into())
}
struct Player {
    ring: Arc<Ring>,
    unit: Option<Unit>,
    bytes: usize,
    pending: VecDeque<(usize, u64)>,
    at: Instant,
}
impl Player {
    fn new(rate: u32, channels: usize, bytes: usize) -> HostResult<Self> {
        let ring = Arc::new(Ring::new(channels, rate, 0, Arc::default()));
        let unit = match OUTPUT.get().unwrap_or(&AudioOutput::Silent) {
            AudioOutput::Silent => None,
            AudioOutput::Speakers => {
                Some(Fresh::new(Kind::Speakers)?.connect(ring.clone(), channels)?)
            }
        };
        Ok(Self {
            ring,
            unit,
            bytes,
            pending: VecDeque::new(),
            at: Instant::now(),
        })
    }
    fn service(&mut self, reset: bool) -> u64 {
        if self.unit.is_none() {
            let delta = self.at.elapsed().as_nanos() * u128::from(self.ring.rate()) / 1_000_000_000;
            if delta > 0 {
                self.at += std::time::Duration::from_nanos(
                    (delta * 1_000_000_000 / u128::from(self.ring.rate())) as u64,
                );
                let mut frames = self.ring.waiting().min(delta as u64) as usize;
                let mut buf = [0.; 1024];
                while frames > 0 {
                    let n = frames.min(512);
                    self.ring.render(
                        &mut buf[..n * self.ring.channels()],
                        self.ring.channels(),
                        0,
                    );
                    frames -= n;
                }
            }
        }
        let played = self.ring.written() - self.ring.waiting();
        while self
            .pending
            .front()
            .is_some_and(|&(_, end)| reset || end <= played)
        {
            if let Some((at, _)) = self.pending.pop_front() {
                // SAFETY: WinMM owns a queued header until completion or reset.
                unsafe {
                    let flags = (at + 24) as *mut u32;
                    flags.write_unaligned((flags.read_unaligned() & !16) | 1);
                }
            }
        }
        played
    }
}
fn with_player(h: u64, f: impl FnOnce(&mut Player) -> u32) -> u32 {
    if h != HANDLE {
        return INVALID;
    }
    let mut lock = PLAYER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = lock.as_mut() else {
        return INVALID;
    };
    p.service(false);
    f(p)
}
pub fn service() {
    with_player(HANDLE, |_| 0);
}
host_fn! {fn waveOutGetNumDevs()->u32{1}}
host_fn! {fn waveInGetDevCapsA()->u32{2}}
fn caps(id: usize, dest: *mut u8, size: u32, wide: bool) -> u32 {
    if id != 0 && id != HANDLE as usize && id as u32 != u32::MAX {
        return 2;
    }
    if dest.is_null() {
        return 11;
    }
    let mut data = [0u8; 84];
    let end = if wide { 72 } else { 40 };
    data[4..8].copy_from_slice(&0x100u32.to_le_bytes());
    for (i, b) in b"Core Audio".iter().enumerate() {
        data[8 + i * if wide { 2 } else { 1 }] = *b;
    }
    data[end..end + 4].copy_from_slice(&0x0088_0888u32.to_le_bytes());
    data[end + 4] = 2;
    // SAFETY: caller provides this many bytes of WAVEOUTCAPS.
    unsafe {
        dest.copy_from_nonoverlapping(data.as_ptr(), (size as usize).min(end + 12));
    }
    0
}
host_fn! {fn waveOutGetDevCapsA(id:usize,dest:*mut u8,size:u32)->u32{caps(id,dest,size,false)}}
host_fn! {fn waveOutGetDevCapsW(id:usize,dest:*mut u8,size:u32)->u32{caps(id,dest,size,true)}}
host_fn! {fn waveOutOpen(out:*mut u64,id:u32,format:*const u8,_callback:u64,_instance:u64,flags:u32)->u32{
 if !matches!(id,0|u32::MAX){return 2}
 if format.is_null(){return 11}
 if flags&0x70000!=0{return 8} // only polling, never promise a callback we cannot make
 // SAFETY: WAVEFORMATEX's common prefix.
 let word=|i:usize|unsafe{format.add(i).cast::<u16>().read_unaligned()};
 let channels=word(2) as usize;
 let rate=unsafe{format.add(4).cast::<u32>().read_unaligned()};
 let bytes=match unsafe{hn_audio::source::Format::read(format as u64)}.map(|f|f.samples){Ok(hn_audio::source::Samples::Pcm16)=>2,Ok(hn_audio::source::Samples::Float)=>4,_=>return BAD_FORMAT};
 if !(1..=2).contains(&channels)||!(8000..=96000).contains(&rate)||word(12) as usize!=bytes*channels{return BAD_FORMAT}
 if flags&1!=0{return 0}
 if out.is_null(){return 11}
 let mut player=PLAYER.lock().unwrap_or_else(|e|e.into_inner());
 if player.is_some(){return 4}
 let Ok(next)=Player::new(rate,channels,bytes) else{return 6};
 *player=Some(next);
 unsafe{out.write_unaligned(HANDLE)};0
}}
fn header(h: u64, ptr: *mut u8, size: u32, op: u32) -> u32 {
    if ptr.is_null() || size < 48 {
        return 11;
    }
    with_player(h, |p| {
        // SAFETY: the header, data and flags are owned by the game until queued.
        unsafe {
            let flags = ptr.add(24).cast::<u32>();
            let old = flags.read_unaligned();
            if old & 16 != 0 {
                return PLAYING;
            }
            match op {
                0 => flags.write_unaligned(old | 2),
                1 => flags.write_unaligned(old & !2),
                _ => {
                    if old & 2 == 0 {
                        return UNPREPARED;
                    }
                    if old & 12 != 0 {
                        return 8;
                    }
                    let data = ptr.cast::<*const u8>().read_unaligned();
                    let len = ptr.add(8).cast::<u32>().read_unaligned() as usize;
                    let stride = p.bytes * p.ring.channels();
                    if data.is_null() || !len.is_multiple_of(stride) {
                        return 11;
                    }
                    if (len / stride) as u64 > p.ring.room() {
                        return 7;
                    }
                    let raw = std::slice::from_raw_parts(data, len);
                    let frames: Vec<f32> = if p.bytes == 2 {
                        raw.as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| i16::from_le_bytes(*b) as f32 / 32768.)
                            .collect()
                    } else {
                        raw.as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .collect()
                    };
                    if !p.ring.push(&frames) {
                        return 7;
                    }
                    flags.write_unaligned((old | 16) & !1);
                    p.pending.push_back((ptr as usize, p.ring.written()));
                }
            }
            0
        }
    })
}
host_fn! {fn waveOutPrepareHeader(h:u64,ptr:*mut u8,size:u32)->u32{header(h,ptr,size,0)}}
host_fn! {fn waveOutUnprepareHeader(h:u64,ptr:*mut u8,size:u32)->u32{header(h,ptr,size,1)}}
host_fn! {fn waveOutWrite(h:u64,ptr:*mut u8,size:u32)->u32{header(h,ptr,size,2)}}
host_fn! {fn waveOutGetPosition(h:u64,ptr:*mut u32,size:u32)->u32{
 if ptr.is_null()||size<8{return 11}
 with_player(h,|p|{
 let n=p.service(false);
 // SAFETY: caller supplied an MMTIME buffer with at least two words.
 unsafe{let (kind,value)=match ptr.read_unaligned(){2=>(2,n),4=>(4,n*(p.bytes*p.ring.channels()) as u64),_=>(1,n*1000/u64::from(p.ring.rate()))};
 ptr.write_unaligned(kind);ptr.add(1).write_unaligned(value as u32);}0
 })
}}
host_fn! {fn waveOutReset(h:u64)->u32{with_player(h,|p|{
 let Ok(next)=Player::new(p.ring.rate(),p.ring.channels(),p.bytes) else{return 6};
 p.service(true);*p=next;0
})}}
host_fn! {fn waveOutClose(h:u64)->u32{
 if h!=HANDLE{return INVALID}
 let mut lock=PLAYER.lock().unwrap_or_else(|e|e.into_inner());
 let Some(p)=lock.as_mut() else{return INVALID};
 p.service(false);if !p.pending.is_empty(){return PLAYING}
 *lock=None;0
}}
pub static FUNCTIONS: &[HostFunction] = host_table! {"winmm.dll":waveOutGetNumDevs,waveInGetDevCapsA,waveOutGetDevCapsA,waveOutGetDevCapsW,waveOutOpen,waveOutPrepareHeader,waveOutUnprepareHeader,waveOutWrite,waveOutGetPosition,waveOutReset,waveOutClose};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_reaches_ring_and_reset_returns_header() {
        let mut player = Player::new(48000, 2, 2).unwrap();
        // No physical device. Exercise the actual guest WAVEHDR path.
        assert!(player.unit.is_none());
        player.at = Instant::now();
        *PLAYER.lock().unwrap() = Some(player);
        let data = [-32768i16, 16384, 8192, 0];
        let mut hdr = [0u64; 6];
        hdr[0] = data.as_ptr() as u64;
        hdr[1] = 8;
        let ptr = hdr.as_mut_ptr().cast();
        assert_eq!(header(HANDLE, ptr, 48, 0), 0);
        assert_eq!(header(HANDLE, ptr, 48, 2), 0);
        let mut guard = PLAYER.lock().unwrap();
        let p = guard.as_mut().unwrap();
        let mut out = [0.; 4];
        p.ring.render(&mut out, 2, 0);
        assert_eq!(out, [-1., 0.5, 0.25, 0.]);
        p.service(true);
        assert_eq!(hdr[3] & 19, 3);
        *guard = None;
    }
}
