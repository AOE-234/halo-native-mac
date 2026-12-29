//! Miles runs its original sample, 3D and DSP code. Supply its WinMM output
//! device here. The real-time callback only pulls from hn-audio's ring.
//! Only the scheduled guest worker writes WAVEHDR flags or calls Miles.
//!
//! The engine opens two drivers (6cb432, 6cb46d) and shuts all sound down if
//! one fails. Each has a handle and a line of its own, and a line stays open
//! until the match is over: Miles tries a new driver out by resetting it
//! twice, and that must not open the Mac's output again.
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, call_guest,
    hooks::call_guest_at,
    host_fn, host_table, loud_stop,
    services::{AudioOutput, ThreadStart, blocking},
};
use hn_audio::{
    AudioServices,
    clock::now,
    line::Line,
    report,
    source::{Format, Samples},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};
/// Any number will do that is neither 0 nor -1, which stand for a device.
const FIRST_HANDLE: u64 = 0x4842_5741;
const PREP: u32 = 2;
const QUEUED: u32 = 16;
const DONE: u32 = 1;
const OPEN: u64 = 0x3bb;
const CLOSE: u64 = 0x3bc;
const COMPLETE: u64 = 0x3bd;
#[derive(Clone, Copy)]
struct Notice {
    /// The output it is about.
    handle: u64,
    kind: u32,
    target: u64,
    user: u64,
}
struct Device {
    line: Arc<Line>,
    /// Headers, and the frame at which each is over.
    queue: VecDeque<(u64, u64)>,
    notice: Notice,
}
static CONFIG: OnceLock<(AudioServices, AudioOutput)> = OnceLock::new();
/// The lock is never held while the turn is given up, so whoever has the turn gets it at once.
static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());
/// Lines that nobody has open now.
static IDLE: Mutex<Vec<Arc<Line>>> = Mutex::new(Vec::new());
/// Told when an output gets its first buffer, is reset or closes, so that `drain` need not look on a clock.
static CHANGED: Condvar = Condvar::new();
static NEXT: AtomicU64 = AtomicU64::new(FIRST_HANDLE);
fn lock<T>(what: &'static Mutex<T>) -> MutexGuard<'static, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}
fn find(devices: &mut [Device], handle: u64) -> Option<&mut Device> {
    devices.iter_mut().find(|d| d.notice.handle == handle)
}
fn line(handle: u64) -> Option<Arc<Line>> {
    find(&mut lock(&DEVICES), handle).map(|d| d.line.clone())
}
pub fn install(services: AudioServices, output: AudioOutput) -> HostResult<()> {
    CONFIG
        .set((services, output))
        .map_err(|_| HostError("Miles already configured".into()))?;
    crate::devices::one_sound_device()?;
    hn_win32::provide(FUNCTIONS);
    Ok(())
}
fn config() -> &'static (AudioServices, AudioOutput) {
    CONFIG
        .get()
        .unwrap_or_else(|| loud_stop("Miles output not configured"))
}

/// "As Windows is set up": Miles then asks a DSOUND.DLL for the speakers (2abc0), and there is none.
const AS_WINDOWS_IS: u32 = 0x10;
const STEREO: u32 = 2;
fn speakers(asked: u32) -> u32 {
    if asked == AS_WINDOWS_IS {
        STEREO
    } else {
        asked
    }
}
host_fn! {
    /// In front of Miles' own function, for the engine only. Two things are different.
    ///
    /// * Stereo in place of the kind of speakers that Windows knows.
    /// * Shorter pieces. Miles keeps `waveOut` filled with 250 ms (5 pieces of 50) unless told otherwise, and mixes
    ///   48 ms ahead with DirectSound, which it uses on Windows. The least it does here is 4 pieces of 25 ms (2c667,
    ///   2cda0): so much later is a shot heard than seen.
    fn AIL_open_digital_driver[ctx](rate: u32, bits: u32, channels: u32, flags: u32) -> u64 {
        const LONGEST_PIECE: u64 = 15;
        const ALL_PIECES: u64 = 18;
        let miles = |name: &str, args: &[u64]| {
            let own = config().0.images.export(crate::FILES[3].base, name);
            let own = own.unwrap_or_else(|| loud_stop(&format!("mss64.dll has no {name}")));
            // SAFETY: the engine called this function, in its turn; Miles' own functions with their own arguments.
            unsafe { call_guest_at(ctx, own, args) }
        };
        miles("AIL_set_preference", &[LONGEST_PIECE, 0x1000]);
        miles("AIL_set_preference", &[ALL_PIECES, 0x4000]);
        let channels = speakers(channels);
        miles("AIL_open_digital_driver", &[rate.into(), bits.into(), channels.into(), flags.into()])
    }
}
pub(crate) const DOOR: &[HostFunction] = host_table! {"mss64.dll":AIL_open_digital_driver};

fn notify(ctx: *mut GuestCtx, n: Notice, message: u64, hdr: u64) {
    let services = &config().0;
    let (f, args) = match n.kind {
        0 => return,
        0x30000 => (
            services.images.function_at(n.target),
            vec![n.handle, message, n.user, hdr, 0],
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
/// Waits outside the game's turn until `drain` has something to look at. `seen`: the first buffer it saw.
fn rest(handle: u64, seen: Option<(u64, u64)>, wait: Duration) {
    let mut devices = lock(&DEVICES);
    if find(&mut devices, handle).is_some_and(|d| d.queue.front().copied() == seen) {
        drop(CHANGED.wait_timeout(devices, wait));
    }
}
host_fn! {
    fn drain[ctx](handle: u64) -> u32 {
        let turns = config().0.turns;
        loop {
            let Some(line) = line(handle) else { return 0 };
            // Not under the lock: it may give up the turn.
            let (_, over) = line.progress(now());
            let (first, done) = {
                let mut devices = lock(&DEVICES);
                let Some(d) = find(&mut devices, handle) else { return 0 };
                let first = d.queue.front().copied();
                (first, d.queue.pop_front_if(|(_, end)| *end <= over).map(|(h, _)| (d.notice, h)))
            };
            if let Some((n, h)) = done {
                complete(ctx, n, h)
            } else {
                let wait = next_look(first.map(|(_, end)| end), over, line.ring().rate());
                blocking(turns, || rest(handle, first, wait))
            }
        }
    }
}
const WAYS: [&str; 2] = ["waveOut 1", "waveOut 2"];
static OPENED: AtomicUsize = AtomicUsize::new(0);
/// One that was open before, or a new one. May give up the turn.
fn open_line(rate: u32, channels: usize) -> Arc<Line> {
    let mut idle = lock(&IDLE);
    let fits = |l: &Arc<Line>| l.ring().rate() == rate && l.ring().channels() == channels;
    if let Some(at) = idle.iter().position(fits) {
        return idle.swap_remove(at);
    }
    drop(idle);
    let (svc, output) = config();
    Arc::new(Line::open(
        svc.turns,
        *output,
        rate,
        channels,
        report::way(WAYS[OPENED.fetch_add(1, Relaxed).min(WAYS.len() - 1)]),
        now(),
    ))
}
fn close_line(line: Arc<Line>) {
    line.clear();
    line.set_fed(false);
    lock(&IDLE).push(line);
}
host_fn! {
    fn waveOutGetNumDevs() -> u32 {
        1
    }
}
host_fn! {
    fn waveOutGetID(h: u64, out: *mut u32) -> u32 {
        if line(h).is_none() || out.is_null() {
            return 5;
        }
        unsafe { out.write_unaligned(0) };
        0
    }
}
host_fn! {
    fn waveOutGetDevCapsA(id: u64, p: *mut u8, size: u32) -> u32 {
        if !matches!(id, 0 | 0xffffffff | u64::MAX) && line(id).is_none() || p.is_null() {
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
        // SAFETY: a WAVEFORMATEX, or the long form with cbSize.
        let format = match unsafe { Format::read(fmt as u64) } {
            Ok(f) if f.samples == Samples::Pcm16
                && matches!(f.channels, 1 | 2)
                && f.block as usize == 2 * f.channels
                && (8000..=96000).contains(&f.rate) => f,
            _ => return 32,
        };
        if flags & 1 != 0 {
            return 0;
        }
        let notice = Notice {
            handle: NEXT.fetch_add(1, Relaxed),
            kind: flags & 0x70000,
            target,
            user,
        };
        if out.is_null() || !matches!(notice.kind, 0 | 0x30000 | 0x50000) {
            return 11;
        }
        let line = open_line(format.rate, format.channels);
        line.set_fed(true);
        lock(&DEVICES).push(Device {
            line,
            queue: VecDeque::new(),
            notice,
        });
        let worker = config().0.turns.spawn(ThreadStart {
            entry: drain,
            argument: notice.handle,
            stack_size: 2 << 20,
            priority: 1,
            suspended: false,
        });
        if worker.is_err() {
            take(notice.handle);
            return 1;
        }
        unsafe { out.write_unaligned(notice.handle) };
        notify(ctx, notice, OPEN, 0);
        0
    }
}
/// Its worker ends by itself.
fn take(handle: u64) {
    let mut devices = lock(&DEVICES);
    let at = devices.iter().position(|d| d.notice.handle == handle);
    let gone = at.map(|at| devices.remove(at));
    drop(devices);
    CHANGED.notify_all();
    if let Some(d) = gone {
        close_line(d.line);
    }
}
fn prepare(h: u64, header: u64, size: u32, set: bool) -> u32 {
    if line(h).is_none() {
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
        let Some(line) = line(h) else { return 5 };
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
            let frame = 2 * line.ring().channels();
            if data.is_null() || n == 0 || !n.is_multiple_of(frame) || n > 1 << 20 {
                return 11;
            }
            if !line.write(&pcm(std::slice::from_raw_parts(data, n)), now()) {
                return 7;
            }
            f.write_unaligned((old | QUEUED) & !DONE);
        }
        let mut devices = lock(&DEVICES);
        let Some(d) = find(&mut devices, h) else { return 5 };
        d.queue.push_back((header, line.ring().written()));
        if d.queue.len() == 1 {
            CHANGED.notify_all();
        }
        0
    }
}
host_fn! {
    /// Every buffer comes back at once. The output itself goes on.
    fn waveOutReset[ctx](h: u64) -> u32 {
        let (notice, queue) = {
            let mut devices = lock(&DEVICES);
            let Some(d) = find(&mut devices, h) else { return 5 };
            d.line.clear();
            (d.notice, std::mem::take(&mut d.queue))
        };
        CHANGED.notify_all();
        for (p, _) in queue {
            complete(ctx, notice, p)
        }
        0
    }
}
host_fn! {
    fn waveOutClose[ctx](h: u64) -> u32 {
        let notice = {
            let mut devices = lock(&DEVICES);
            let Some(d) = find(&mut devices, h) else { return 5 };
            if !d.queue.is_empty() {
                return 33;
            }
            d.notice
        };
        take(h);
        notify(ctx, notice, CLOSE, 0);
        0
    }
}
pub(crate) const FUNCTIONS: &[HostFunction] = host_table! {"winmm.dll":waveOutGetNumDevs,waveOutGetID,waveOutGetDevCapsA,waveOutOpen,waveOutPrepareHeader,waveOutUnprepareHeader,waveOutWrite,waveOutReset,waveOutClose};

#[cfg(test)]
mod tests;
