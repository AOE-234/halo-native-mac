//! Miles runs its original sample, 3D and DSP code. Supply its WinMM output
//! device here. The real-time callback only pulls from hn-audio's ring.
//! Only the scheduled guest worker writes WAVEHDR flags or calls Miles.
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, call_guest, host_fn, host_table, loud_stop,
    services::{AudioOutput, ThreadStart, blocking},
};
use hn_audio::{
    AudioServices,
    coreaudio::{Fresh, Kind, Unit},
    ring::Ring,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};
const HANDLE: u64 = 0x4842_5741;
const PREP: u32 = 2;
const QUEUED: u32 = 16;
const DONE: u32 = 1;
const OPEN: u64 = 0x3bb;
const CLOSE: u64 = 0x3bc;
const COMPLETE: u64 = 0x3bd;
#[derive(Clone, Copy)]
struct Notice {
    kind: u32,
    target: u64,
    user: u64,
}
struct Device {
    ring: Arc<Ring>,
    _unit: Option<Unit>,
    queue: VecDeque<(u64, u64)>,
    notice: Notice,
    silent: bool,
    start: Instant,
    consumed: u64,
    epoch: u64,
}
impl Device {
    /// Frames the silent output should have played by now.
    fn due(&self) -> u64 {
        (self.start.elapsed().as_secs_f64() * f64::from(self.ring.rate())) as u64
    }
}
static CONFIG: OnceLock<(AudioServices, AudioOutput)> = OnceLock::new();
static DEVICE: Mutex<Option<Device>> = Mutex::new(None);
/// Told when the output gets its first buffer, is reset or closes, so that `drain` need not look on a clock.
static CHANGED: Condvar = Condvar::new();
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
fn lock() -> std::sync::MutexGuard<'static, Option<Device>> {
    DEVICE.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn install(services: AudioServices, output: AudioOutput) -> HostResult<()> {
    CONFIG
        .set((services, output))
        .map_err(|_| HostError("Miles already configured".into()))?;
    hn_win32::provide(FUNCTIONS);
    Ok(())
}
fn config() -> &'static (AudioServices, AudioOutput) {
    CONFIG
        .get()
        .unwrap_or_else(|| loud_stop("Miles output not configured"))
}
fn notify(ctx: *mut GuestCtx, n: Notice, message: u64, hdr: u64) {
    let services = &config().0;
    let (f, args) = match n.kind {
        0 => return,
        0x30000 => (
            services.images.function_at(n.target),
            vec![HANDLE, message, n.user, hdr, 0],
        ),
        0x50000 => (
            services
                .windows
                .function("kernel32.dll", "SetEvent")
                .map(|h| h.call),
            vec![n.target],
        ),
        _ => loud_stop("Miles waveOut callback type"),
    };
    let f = f.unwrap_or_else(|| loud_stop("Miles waveOut callback target"));
    // SAFETY: scheduled thread owns the turn, with no outstanding device lock.
    unsafe {
        call_guest(ctx, f, &args);
    }
}
fn flags(header: u64) -> *mut u32 {
    (header as *mut u8).wrapping_add(24).cast()
}
fn complete(ctx: *mut GuestCtx, n: Notice, header: u64) {
    // SAFETY: waveOutWrite retains the prepared header until this notification.
    unsafe {
        let f = flags(header);
        f.write_unaligned((f.read_unaligned() & !QUEUED) | DONE);
    }
    notify(ctx, n, COMPLETE, header)
}
const LONGEST: Duration = Duration::from_millis(20);
/// How long until the first waiting buffer has been played. The hardware takes a few milliseconds of sound
/// at a time, so a moment that has just passed is looked at again after 2 ms, not at once.
fn next_look(end: Option<u64>, played: u64, rate: u32) -> Duration {
    let Some(end) = end else { return LONGEST };
    let left = end.saturating_sub(played) as f64 / f64::from(rate);
    Duration::from_secs_f64(left).clamp(Duration::from_millis(2), LONGEST)
}
/// Waits outside the game's turn until `drain` has something to look at.
fn rest(epoch: u64) {
    let state = lock();
    let Some(d) = state.as_ref().filter(|d| d.epoch == epoch) else {
        return;
    };
    let mut played = d.ring.written() - d.ring.waiting();
    if d.silent {
        played += d.due().saturating_sub(d.consumed);
    }
    let wait = next_look(d.queue.front().map(|(_, end)| *end), played, d.ring.rate());
    drop(CHANGED.wait_timeout(state, wait));
}
host_fn! {
    fn drain[ctx](epoch: u64) -> u32 {
        let turns = config().0.turns;
        loop {
            let ready = {
                let mut state = lock();
                let Some(d) = state.as_mut().filter(|d| d.epoch == epoch) else {
                    return 0;
                };
                if d.silent {
                    let due = d.due();
                    let mut frames = due.saturating_sub(d.consumed).min(d.ring.waiting());
                    let mut samples = [0.; 1024];
                    while frames > 0 {
                        let n = frames.min(512);
                        d.ring.render(&mut samples[..2 * n as usize], 2, 0);
                        frames -= n;
                    }
                    d.consumed = due;
                }
                let played = d.ring.written() - d.ring.waiting();
                d.queue
                    .pop_front_if(|(_, end)| *end <= played)
                    .map(|(h, _)| (d.notice, h))
            };
            if let Some((n, h)) = ready {
                complete(ctx, n, h)
            } else {
                blocking(turns, || rest(epoch))
            }
        }
    }
}
fn open(rate: u32, channels: usize, silent: bool) -> HostResult<(Arc<Ring>, Option<Unit>)> {
    let ring = Arc::new(Ring::new(channels, rate, 1, Arc::default()));
    let unit = if silent {
        None
    } else {
        Some(Fresh::new(Kind::Speakers)?.connect(ring.clone(), 2)?)
    };
    Ok((ring, unit))
}
host_fn! {
    fn waveOutGetNumDevs() -> u32 {
        1
    }
}
host_fn! {
    fn waveOutGetID(h: u64, out: *mut u32) -> u32 {
        if h != HANDLE || out.is_null() {
            return 5;
        }
        unsafe { out.write_unaligned(0) };
        0
    }
}
host_fn! {
    fn waveOutGetDevCapsA(id: u64, p: *mut u8, size: u32) -> u32 {
        if !matches!(id, 0 | HANDLE | 0xffffffff | u64::MAX) || p.is_null() {
            return 2;
        }
        let mut caps = [0u8; 52];
        caps[8..19].copy_from_slice(b"Core Audio\0");
        caps[40..44].copy_from_slice(&0xccccu32.to_le_bytes());
        caps[44] = 2;
        unsafe { p.copy_from_nonoverlapping(caps.as_ptr(), caps.len().min(size as usize)) };
        0
    }
}
host_fn! {
    fn waveOutOpen[ctx](out: *mut u64, id: u32, fmt: *const u8, target: u64, user: u64, flags: u32) -> u32 {
        if id != 0 && id != u32::MAX {
            return 2;
        }
        if fmt.is_null() {
            return 11;
        }
        let read = |at: usize| unsafe { fmt.add(at).cast::<u16>().read_unaligned() };
        let channels = read(2) as usize;
        let rate = unsafe { fmt.add(4).cast::<u32>().read_unaligned() };
        if read(0) != 1
            || !matches!(channels, 1 | 2)
            || read(14) != 16
            || read(12) != channels as u16 * 2
            || !(8000..=96000).contains(&rate)
        {
            return 32;
        }
        if flags & 1 != 0 {
            return 0;
        }
        let notice = Notice {
            kind: flags & 0x70000,
            target,
            user,
        };
        if out.is_null() || !matches!(notice.kind, 0 | 0x30000 | 0x50000) {
            return 11;
        }
        if lock().is_some() {
            return 4;
        }
        let (svc, output) = config();
        let silent = *output == AudioOutput::Silent;
        let Ok((ring, unit)) = blocking(svc.turns, || open(rate, channels, silent)) else {
            return 1;
        };
        let epoch = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut d = lock();
            if d.is_some() {
                return 4;
            }
            *d = Some(Device {
                ring,
                _unit: unit,
                queue: VecDeque::new(),
                notice,
                silent,
                start: Instant::now(),
                consumed: 0,
                epoch,
            });
        }
        if svc
            .turns
            .spawn(ThreadStart {
                entry: drain,
                argument: epoch,
                stack_size: 2 << 20,
                priority: 1,
                suspended: false,
            })
            .is_err()
        {
            lock().take();
            return 1;
        }
        unsafe { out.write_unaligned(HANDLE) };
        notify(ctx, notice, OPEN, 0);
        0
    }
}
fn prepare(h: u64, header: u64, size: u32, set: bool) -> u32 {
    if h != HANDLE || lock().is_none() {
        return 5;
    }
    if header == 0 || size < 48 {
        return 11;
    }
    let p = flags(header);
    // SAFETY: the WinMM caller supplied a writable 64-bit WAVEHDR.
    unsafe {
        let v = p.read_unaligned();
        if v & QUEUED != 0 {
            return 33;
        }
        p.write_unaligned(if set { v | PREP } else { v & !PREP });
    }
    0
}
host_fn! {
    fn waveOutPrepareHeader(h: u64, p: u64, n: u32) -> u32 {
        prepare(h, p, n, true)
    }
}
host_fn! {
    fn waveOutUnprepareHeader(h: u64, p: u64, n: u32) -> u32 {
        prepare(h, p, n, false)
    }
}
fn pcm(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.)
        .collect()
}
host_fn! {
    fn waveOutWrite(h: u64, header: u64, size: u32) -> u32 {
        let mut state = lock();
        let Some(d) = state.as_mut().filter(|_| h == HANDLE) else {
            return 5;
        };
        if header == 0 || size < 48 {
            return 11;
        }
        let p = header as *const u8;
        // SAFETY: WAVEHDR.lpData points to dwBufferLength readable PCM bytes.
        unsafe {
            let f = flags(header);
            let old = f.read_unaligned();
            if old & PREP == 0 {
                return 34;
            }
            if old & QUEUED != 0 {
                return 33;
            }
            if old & 12 != 0 {
                loud_stop("Miles waveOutWrite loop")
            }
            let data = p.cast::<*const u8>().read_unaligned();
            let n = p.add(8).cast::<u32>().read_unaligned() as usize;
            if data.is_null() || n == 0 || !n.is_multiple_of(2 * d.ring.channels()) || n > 1 << 20 {
                return 11;
            }
            if !d.ring.push(&pcm(std::slice::from_raw_parts(data, n))) {
                return 7;
            }
            f.write_unaligned((old | QUEUED) & !DONE);
        }
        let end = d.ring.written();
        d.queue.push_back((header, end));
        if d.queue.len() == 1 {
            // The silent output has played nothing while there was nothing to play.
            d.consumed = d.due();
            CHANGED.notify_all();
        }
        0
    }
}
host_fn! {
    fn waveOutReset[ctx](h: u64) -> u32 {
        let turns = config().0.turns;
        let (rate, channels, silent, epoch) = {
            let state = lock();
            let Some(d) = state.as_ref().filter(|_| h == HANDLE) else {
                return 5;
            };
            (d.ring.rate(), d.ring.channels(), d.silent, d.epoch)
        };
        // Starting and stopping the Mac's output can take many milliseconds: the game goes on meanwhile.
        let Ok((ring, unit)) = blocking(turns, || open(rate, channels, silent)) else {
            return 1;
        };
        let (notice, queue, old) = {
            let mut state = lock();
            let Some(d) = state.as_mut().filter(|d| d.epoch == epoch) else {
                // Closed by another thread while the new output started.
                drop(state);
                blocking(turns, || drop(unit));
                return 5;
            };
            let old = std::mem::replace(&mut d._unit, unit);
            d.ring = ring;
            d.start = Instant::now();
            d.consumed = 0;
            (d.notice, std::mem::take(&mut d.queue), old)
        };
        CHANGED.notify_all();
        for (p, _) in queue {
            complete(ctx, notice, p)
        }
        blocking(turns, || drop(old));
        0
    }
}
host_fn! {
    fn waveOutClose[ctx](h: u64) -> u32 {
        let mut state = lock();
        let Some(d) = state.as_ref().filter(|_| h == HANDLE) else {
            return 5;
        };
        if !d.queue.is_empty() {
            return 33;
        }
        let n = d.notice;
        let old = state.take();
        drop(state);
        CHANGED.notify_all();
        blocking(config().0.turns, || drop(old));
        notify(ctx, n, CLOSE, 0);
        0
    }
}
pub(crate) const FUNCTIONS: &[HostFunction] = host_table! {"winmm.dll":waveOutGetNumDevs,waveOutGetID,waveOutGetDevCapsA,waveOutOpen,waveOutPrepareHeader,waveOutUnprepareHeader,waveOutWrite,waveOutReset,waveOutClose};
#[test]
fn output_offline() {
    let (ring, _) = open(48000, 2, true).unwrap();
    let expected = pcm(&[0, 128, 0, 64, 0, 0, 255, 127]);
    assert_eq!(expected, [-1., 0.5, 0., 32767. / 32768.]);
    let mut unit = Fresh::new(Kind::Offline)
        .unwrap()
        .connect(ring.clone(), 2)
        .unwrap();
    assert!(ring.push(&expected));
    assert_eq!(unit.pull(2).unwrap(), expected);
}
#[test]
fn the_worker_sleeps_until_the_next_buffer_ends() {
    let ms = Duration::from_millis;
    assert_eq!(next_look(None, 0, 48_000), LONGEST);
    assert_eq!(next_look(Some(960 + 480), 960, 48_000), ms(10));
    // A long buffer is still looked at often enough to notice a reset, one that is due not all the time.
    assert_eq!(next_look(Some(48_000), 0, 48_000), LONGEST);
    assert_eq!(next_look(Some(10), 10, 48_000), ms(2));
    assert_eq!(next_look(Some(10), 900, 48_000), ms(2));
}
