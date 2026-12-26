//! One game per process, with a file-backed local controller link.
//! Pausing, takeover and Forge writes are acknowledged at the engine boundary.
use crate::{
    MENU_PRESSED, Ptr, SHUTDOWN,
    engine::{self, Object},
    now_ms,
    options::Settings,
    screen::Display,
};
use halo_wire::{HCPad, Link, PAUSE, STOP, key::*};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    sync::{
        Mutex,
        atomic::{
            AtomicBool, AtomicI32, AtomicU32, AtomicU64,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
};
use windows::{
    Win32::{
        Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW},
        System::{Com::CoCreateGuid, Threading::Sleep},
    },
    core::PCWSTR,
};

#[derive(Default)]
pub struct Player {
    pub polls: AtomicU32,
    pub identities: AtomicU32,
    pub profiles: AtomicU32,
    pub active: AtomicU32,
}
#[derive(Default)]
struct Timings {
    samples: Vec<f64>,
    shot: u32,
    last: f64,
}

pub struct Game {
    pub s: Settings,
    pub screen: Display,
    pub link: Option<Link>,
    pub state: AtomicI32,
    pub stage: AtomicI32,
    pub reason: AtomicI32,
    pub frames: AtomicU32,
    pub loaded: AtomicBool,
    pub seats: [Player; 4],
    pub arrival: crate::arrival::Arrival,
    pub profile: [usize; 4],
    pub guid: windows::core::GUID,
    pub retire: AtomicBool,
    pub retired: AtomicBool,
    pub editor: AtomicBool,
    pub simulate: AtomicU64,
    pub proof: AtomicU64,
    pub bucket: AtomicI32,
    pub last_roster: AtomicI32,
    fps_base: AtomicU32,
    fps_at: AtomicU64,
    trusted: AtomicBool,
    pending: AtomicU32,
    timings: Mutex<Timings>,
}
impl Game {
    pub fn new(s: Settings, screen: Display, link: Option<Link>) -> Self {
        let profile = engine::profiles(&s);
        let guid = if s.seed != 0 {
            windows::core::GUID::from_u128(u128::from(s.seed) << 64 | 0x8000_0000_0000_0001)
        } else {
            unsafe { CoCreateGuid() }.unwrap_or_default()
        };
        let times = Timings {
            samples: Vec::with_capacity(if s.bench { 6500 } else { 0 }),
            shot: 0,
            last: -1.0e9,
        };
        Self {
            arrival: crate::arrival::Arrival::new(&s.title, s.mode, s.map, s.seats),
            s,
            screen,
            link,
            profile,
            guid,
            seats: Default::default(),
            state: (-1).into(),
            stage: (-1).into(),
            reason: (-1).into(),
            frames: 0.into(),
            loaded: false.into(),
            editor: false.into(),
            trusted: false.into(),
            retire: false.into(),
            retired: false.into(),
            simulate: 0.into(),
            proof: 0.into(),
            bucket: (-1).into(),
            last_roster: (-1).into(),
            fps_base: 0.into(),
            fps_at: 0.into(),
            pending: 0.into(),
            timings: Mutex::new(times),
        }
    }
    pub fn status(&self, slot: usize, value: u32) {
        if let Some(link) = &self.link {
            link.set(slot, value)
        }
    }
    pub fn change(&self, next: i32) {
        self.status(STATE, next as u32);
        match next {
            1 | 9 => self.loaded.store(true, Release),
            0 | 5 | 10 | 13 => self.loaded.store(false, Release),
            _ => {}
        }
        if self.state.swap(next, AcqRel) != next {
            note!("State {next} at frame {}", self.frames.load(Relaxed));
        }
        let at = self.simulate.load(Acquire);
        let now = now_ms() as u64;
        if matches!(next, 1 | 9) {
            self.arrival.running(now);
        }
        if next == 1 && at == 0 {
            let intro = self.s.mode == 3 && matches!(self.s.title.as_str(), "halo4" | "groundhog");
            self.simulate
                .store(now + if intro { 13000 } else { 4800 }, Release);
        }
        if next == 9 && (at == 0 || at > now) {
            self.simulate.store(now, Release)
        }
    }
    pub fn controller(&self, i: usize) -> HCPad {
        let counts = &self.seats[i];
        if counts.polls.fetch_add(1, Relaxed) == 0 {
            note!("Seat {} first poll", i + 1)
        }
        if let Some(pad) = crate::reference::pad(i) {
            if pad.active() {
                counts.active.fetch_add(1, Relaxed);
            }
            return pad;
        }
        let mut pad = match &self.link {
            Some(link) if self.trusted.load(Acquire) => link.game_sample(i),
            _ => HCPad::default(),
        };
        if self.s.script && self.simulate.load(Acquire) > 0 {
            let mut t = (now_ms() - self.simulate.load(Acquire) as f64) / 1000.0;
            if t > 0.0 && matches!(self.s.mode, 1 | 2) {
                t %= 14.0
            }
            if t > 1.0 + i as f64 * 2.0 && t < 2.0 + i as f64 * 2.0 {
                pad.rx = if i.is_multiple_of(2) { 25200 } else { -25200 };
                pad.ly = 12000;
            }
            if t > 10.0 && t < 11.0 {
                pad.buttons = 0x1000
            }
            if self.s.mode == 1 && (2.0..2.4).contains(&t) {
                pad.buttons = 0x8000
            }
        }
        if pad.active() {
            counts.active.fetch_add(1, Relaxed);
        }
        if self.s.response {
            self.status(OBS_READ + i, pad.action())
        }
        pad
    }
    pub fn frame(&self, swap: Ptr) {
        if self.retire.load(Acquire) {
            if !self.retired.load(Acquire) {
                let idle = self.screen.drain();
                note!(
                    "Graphics retirement, frame {}, GPU idle {}",
                    self.frames.load(Acquire),
                    idle as u8
                );
                self.retired.store(true, Release);
            }
            // The single-match process is writing its last measurements.
            while self.retire.load(Acquire) {
                unsafe { Sleep(50) }
            }
            return;
        }
        let frame = self.frames.fetch_add(1, Relaxed).wrapping_add(1);
        let t = now_ms();
        let then = f64::from_bits(self.fps_at.load(Relaxed));
        if t - then >= 500.0 {
            let previous = self.fps_base.swap(frame, Relaxed);
            if then > 0.0 {
                self.status(
                    FPS10,
                    (10000.0 * f64::from(frame - previous) / (t - then)).round() as u32,
                );
            }
            self.fps_at.store(t.to_bits(), Relaxed);
        }
        // This records the first frame callback after a read, not pixel
        // visibility. Readbacks and GPU waits stay exclusive to diagnostics.
        if let Some(link) = &self.link {
            for i in 0..self.s.seats {
                link.set(FRAME_ACK + i, link.get(READ_ACK + i));
            }
        }
        self.status(FRAMES, frame);
        if self.s.response {
            self.screen.measure(swap, frame)
        }
        if frame == 1 || frame.is_multiple_of(600) {
            note!("Frame {frame}")
        }
        self.reference_frame(swap, frame);
        crate::neighbours::frame(&self.screen, swap, frame);
        if !self.s.bench && !self.s.shots && !self.s.proof {
            return;
        }
        let mut detail = self.timings.lock().unwrap();
        if self.s.bench {
            detail.samples.push(t);
            if let Some(link) = &self.link {
                let shot = link.get(SHOT_REQUEST);
                if shot != 0 && detail.shot != shot {
                    detail.shot = shot;
                    let path = format!(r"C:\Couch\check-{}-{shot}.bmp", self.s.token);
                    self.status(
                        SHOT_FRAME,
                        if self.screen.capture(&path, swap) {
                            frame
                        } else {
                            0
                        },
                    );
                    self.status(SHOT_FINISHED, shot);
                }
            }
        }
        let due = self.proof.load(Acquire) as f64;
        let sim = self.simulate.load(Acquire) as f64;
        let span = if self.s.sparse {
            5000.0
        } else if sim > 0.0 && t > sim && t - sim < 10500.0 {
            500.0
        } else {
            3000.0
        };
        if (due > 0.0 && t >= due) || (self.s.shots && t - detail.last >= span) {
            self.proof.store(0, Release);
            detail.last = t;
            if !self
                .screen
                .capture(&format!(r"C:\Couch\frame-{frame:06}.bmp"), swap)
            {
                note!("Frame capture failed")
            }
        }
    }
    /// A shot tick T saves the first frame presented after tick T has run.
    fn reference_frame(&self, swap: Ptr, frame: u32) {
        use std::sync::atomic::AtomicUsize;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let s = &self.s;
        if s.record.is_empty() {
            return;
        }
        let tick = crate::reference::TICK.load(Acquire);
        let next = NEXT.load(Relaxed);
        let due = s.shot_ticks.get(next).is_some_and(|t| tick >= *t);
        if due {
            NEXT.store(next + 1, Relaxed);
            let name = format!(r"{}\frame-{tick:05}.bmp", crate::reference::DIR);
            let ok = self.screen.capture(&name, swap);
            note!("Reference frame {frame} at tick {tick}, saved {}", ok as u8);
        }
        if s.draws {
            // The draw list and complete draws belong to the frame that ends
            // with the picture of the last shot tick.
            let last = s.shot_ticks.last().copied().unwrap_or(0);
            let arm = tick + 1 == last;
            crate::samples::ARMED.store(arm, Release);
            crate::capture::frame(frame, arm || tick + 2 == last);
        }
    }
    pub fn complete(&self, id: u32, result: u32) {
        if id == 0 {
            return;
        }
        self.status(SAVE_RESULT, result);
        self.status(SAVE_COMPLETED, id);
        note!("Forge save {id}, result {result}");
    }
    pub fn on_layout(&self, obj: Object) {
        let id = self.pending.swap(0, AcqRel);
        if id == 0 || !self.editor.load(Acquire) {
            return;
        }
        match self.write_layout(obj, id) {
            Ok(()) => self.complete(id, 1),
            Err(e) => {
                note!("Cannot save this Forge layout ({e})");
                self.complete(id, 2)
            }
        }
    }
    fn write_layout(&self, obj: Object, id: u32) -> io::Result<()> {
        if obj.0.is_null() || obj.map() != Some(self.s.map) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = obj.serialized().ok_or(io::ErrorKind::InvalidData)?;
        let relative = format!("{}{}-{id}.mvar", self.s.creation_prefix(), self.s.token);
        if !self.s.valid_creation(&relative) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        fs::create_dir_all(r"C:\Couch\Creations")?;
        let name = format!(r"C:\Couch\{relative}").replace('/', r"\");
        let part = format!("{name}.part");
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&part)?;
        out.write_all(&bytes)?;
        out.sync_all()?;
        drop(out);
        let wide = |n: &str| n.encode_utf16().chain([0]).collect::<Vec<_>>();
        let (from, to) = (wide(&part), wide(&name));
        // The engine's generated layout becomes visible in one operation.
        // No replacement option is passed. An existing save always wins.
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(io::Error::other)?;
        note!(
            "Forge captured {} bytes for map {}",
            bytes.len(),
            self.s.map
        );
        Ok(())
    }
    pub fn report(&self) {
        note!(
            "Finished, state {}, frames {}, engine exit {}",
            self.state.load(Acquire),
            self.frames.load(Acquire),
            self.reason.load(Acquire)
        );
        for (i, p) in self.seats.iter().take(self.s.seats).enumerate() {
            note!(
                "P{} identity={} profile={} polls={} active={}",
                i + 1,
                p.identities.load(Relaxed),
                p.profiles.load(Relaxed),
                p.polls.load(Relaxed),
                p.active.load(Relaxed)
            );
        }
        if self.s.response {
            self.screen.finish()
        }
        let detail = self.timings.lock().unwrap();
        if self.s.bench && !detail.samples.is_empty() {
            let save = || -> io::Result<()> {
                let mut file = BufWriter::new(File::create(r"C:\Couch\times.csv")?);
                writeln!(file, "milliseconds")?;
                for t in &detail.samples {
                    writeln!(file, "{t:.4}")?
                }
                file.flush()
            };
            if let Err(e) = save() {
                note!("Cannot write match timing ({e})")
            }
        }
    }
}

pub struct Monitor {
    heartbeat: f64,
    sequence: u32,
    last: f64,
    pub paused: bool,
    seen: u32,
    requested: f64,
}
impl Monitor {
    pub fn new() -> Self {
        Self {
            heartbeat: now_ms(),
            sequence: 0,
            last: -100.0,
            paused: false,
            seen: 0,
            requested: 0.0,
        }
    }
    pub fn update(&mut self, g: &Game, engine: Object) {
        let Some(link) = &g.link else {
            if MENU_PRESSED.swap(false, AcqRel) {
                SHUTDOWN.store(true, Release)
            }
            return;
        };
        let now = now_ms();
        let next = link.get(SEQ);
        if link.get(NONCE) != g.s.token {
            g.trusted.store(false, Release);
            SHUTDOWN.store(true, Release);
            return;
        }
        if next != self.sequence && next & 1 == 0 {
            self.sequence = next;
            self.heartbeat = now;
            link.set(PAD_SEQ, next);
        }
        let age = (now - self.heartbeat).max(0.0);
        let fresh = age < 270.0 && self.sequence != 0;
        if g.trusted.swap(fresh, AcqRel) != fresh {
            note!(
                "Input stream {}",
                if fresh { "live" } else { "held neutral" }
            )
        }
        let commands = link.get(COMMAND);
        if age > 5000.0 || commands & STOP != 0 {
            SHUTDOWN.store(true, Release);
            return;
        }
        if MENU_PRESSED.swap(false, AcqRel) {
            link.bump(MENU);
        }
        let pause = commands & PAUSE != 0;
        if self.paused != pause && (!pause || g.loaded.load(Acquire)) {
            engine.send(i32::from(!pause));
            self.paused = pause;
            note!("Menu {}", if pause { "open" } else { "closed" });
            link.set(PAUSED, pause as u32);
        }
        if now - self.last > 34.0 {
            link.set(SOURCE_AGE, age as u32);
            link.set(FOCUS, g.screen.focus() as u32);
            for (i, player) in g.seats.iter().take(g.s.seats).enumerate() {
                link.set(PADS_READ + i, player.polls.load(Relaxed));
                link.set(PADS_ACTIVE + i, player.active.load(Relaxed));
            }
            self.last = now;
        }
        if !g.editor.load(Acquire) {
            return;
        }
        let request = link.get(SAVE_REQUEST);
        if request != 0 && request != self.seen && g.pending.load(Acquire) == 0 {
            self.seen = request;
            if !g.loaded.load(Acquire) {
                g.complete(request, 3);
                return;
            }
            self.requested = now;
            g.pending.store(request, Release);
            note!("Forge save requested for map {}", g.s.map);
            engine.send(11);
        } else if g.pending.load(Acquire) != 0 && now - self.requested > 7500.0 {
            g.complete(g.pending.swap(0, AcqRel), 4)
        }
    }
}
