//! One private, page-sized mapping per match. One publisher, independent game readers.
//! No shared references to non-atomic memory cross the process boundary.
use memmap2::MmapMut;
use std::{
    fs::{File, OpenOptions},
    io,
    path::Path,
    sync::atomic::{
        AtomicU32,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
        fence,
    },
};

pub const BYTES: usize = 4096;
pub const MAGIC: u32 = 0x48434c34;
pub const PAUSE: u32 = 1;
pub const STOP: u32 = 2;
pub const STRIDE: usize = 4;
pub mod key {
    pub const SEQ: usize = 0;
    pub const FORMAT: usize = 1;
    pub const NONCE: usize = 2;
    pub const SEATS: usize = 3;
    pub const COMMAND: usize = 4;
    pub const MASK: usize = 5;
    pub const INPUT: usize = 8;
    pub const FRAMES: usize = 32;
    pub const STATE: usize = 33;
    pub const STEP: usize = 34;
    pub const PERCENT: usize = 35;
    pub const ROSTER: usize = 36;
    pub const MENU: usize = 37;
    pub const FPS10: usize = 38;
    pub const STARTED: usize = 39;
    pub const PHASE: usize = 40;
    pub const PADS_READ: usize = 44;
    pub const PADS_ACTIVE: usize = 48;
    pub const RUMBLE: usize = 52;
    pub const SOURCE_AGE: usize = 56;
    pub const PAD_SEQ: usize = 57;
    pub const FOCUS: usize = 58;
    pub const SAVE_REQUEST: usize = 59;
    pub const SAVE_COMPLETED: usize = 60;
    pub const SAVE_RESULT: usize = 61;
    pub const PAUSED: usize = 62;
    pub const SHOT_REQUEST: usize = 63;
    pub const SHOT_FRAME: usize = 64;
    pub const SHOT_FINISHED: usize = 65;
    pub const OBS_READ: usize = 72;
    pub const OBS_FRAME: usize = 76;
    pub const OBS_CAPTURE: usize = 80;
    pub const OBS_QUEUE: usize = 81;
    // Reserved diagnostic words. Acknowledgments are per seat and contain
    // only a publication number, never button values or device identifiers.
    pub const READ_ACK: usize = 84;
    pub const FRAME_ACK: usize = 88;
}
use key::*;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct HCPad {
    pub buttons: u16,
    pub reserved: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub unused: u16,
}
const _: () = assert!(size_of::<HCPad>() == 16 && std::mem::offset_of!(HCPad, lx) == 6);
#[cfg(not(target_endian = "little"))]
compile_error!("Halo controller fields use little-endian pairs.");
impl HCPad {
    #[inline]
    pub fn active(self) -> bool {
        self.buttons != 0
            || self.left_trigger | self.right_trigger != 0
            || self.lx | self.ly | self.rx | self.ry != 0
    }
    pub fn action(self) -> u32 {
        (if self.rx > 7000 {
            1
        } else if self.rx < -7000 {
            2
        } else {
            0
        }) | (u32::from(self.buttons & 0x1000 != 0) << 2)
    }
    #[inline]
    pub fn pack(self) -> [u32; 4] {
        [
            u32::from(self.buttons),
            u32::from(self.left_trigger)
                | u32::from(self.right_trigger) << 8
                | (self.lx as u32) << 16,
            self.ly as u16 as u32 | (self.rx as u32) << 16,
            self.ry as u16 as u32,
        ]
    }
    #[inline]
    pub fn unpack(v: [u32; 4]) -> Self {
        Self {
            buttons: v[0] as u16,
            left_trigger: v[1] as u8,
            right_trigger: (v[1] >> 8) as u8,
            lx: (v[1] >> 16) as i16,
            ly: v[2] as i16,
            rx: (v[2] >> 16) as i16,
            ry: v[3] as i16,
            ..Self::default()
        }
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Metrics {
    pub state: i32,
    pub step: i32,
    pub phase: i32,
    pub frames: u32,
    pub percent: u32,
    pub roster: u32,
    pub pause_requests: u32,
    pub fps10: u32,
    pub ready: u32,
    pub focus: u32,
    pub age: u32,
    pub sequence: u32,
    pub saved: u32,
    pub save_result: u32,
    pub paused: u32,
    pub shot: u32,
    pub shot_frame: u32,
}

/// The owner is kept open and exclusively locked for the whole match.
/// The game peer cannot reset, truncate or take ownership of a mapping.
pub struct Link {
    mapping: MmapMut,
    _file: Option<File>,
    owner: bool,
}
// An older producer publishes the four packets at INPUT under SEQ.
// A new producer also commits a complete snapshot to an alternate bank.
// If the writer gets interrupted the reader can still see the last full
// sample and won't synthesize a release between press and hold.
const COMMIT: usize = 96;
const BANK: usize = 112;
const BANK_WORDS: usize = 32;
impl Link {
    #[cfg(unix)]
    pub fn create(path: impl AsRef<Path>, token: u32, seats: usize) -> io::Result<Self> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        if token == 0 || !(1..=4).contains(&seats) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        // SAFETY: getuid has no arguments or pointer preconditions.
        if !meta.is_file() || meta.nlink() != 1 || meta.uid() != unsafe { libc::getuid() } {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        file.try_lock().map_err(io::Error::from)?;
        file.set_len(BYTES as u64)?;
        // SAFETY: owner holds an exclusive lock and never truncates a live map.
        let mapping = unsafe { MmapMut::map_mut(&file)? };
        let result = Self {
            mapping,
            _file: Some(file),
            owner: true,
        };
        result.reset(token, seats);
        Ok(result)
    }
    #[cfg(unix)]
    fn reset(&self, token: u32, seats: usize) {
        self.set(NONCE, 0);
        for i in 0..BYTES / 4 {
            self.word(i).store(0, Relaxed)
        }
        self.set(FORMAT, MAGIC);
        self.set(SEATS, seats as u32);
        self.set(STATE, u32::MAX);
        self.set(STEP, u32::MAX);
        self.set(NONCE, token);
    }
    /// Only the launcher, after reaping a failed startup process, can reuse its
    /// own locked page. A live game or a leave request must never be reset.
    #[cfg(unix)]
    pub fn retry_loading(&mut self, token: u32, seats: usize) -> bool {
        if !self.owner
            || token == 0
            || !(1..=4).contains(&seats)
            || self.get(NONCE) != token
            || self.get(SEATS) != seats as u32
            || self.get(STARTED) != 1
            || self.get(STATE) != 0
            || self.get(STEP) != 5
            || self.get(FRAMES) != 0
            || self.get(COMMAND) != 0
        {
            return false;
        }
        self.reset(token, seats);
        true
    }
    pub fn attach(path: impl AsRef<Path>, token: u32, seats: usize) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != BYTES as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: the live launcher enforces constant size and atomic access.
        let mapping = unsafe { MmapMut::map_mut(&file)? };
        let result = Self {
            mapping,
            _file: None,
            owner: false,
        };
        if token == 0
            || result.get(FORMAT) != MAGIC
            || result.get(NONCE) != token
            || result.get(SEATS) != seats as u32
            || !(1..=4).contains(&seats)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        result.set(STARTED, 1);
        Ok(result)
    }
    #[inline(always)]
    fn word(&self, i: usize) -> &AtomicU32 {
        assert!(i < BYTES / 4);
        // SAFETY: mapping is page-aligned, length checked. Only 4-byte
        // atomic accesses are permitted anywhere in this mapped page.
        unsafe { &*self.mapping.as_ptr().cast::<AtomicU32>().add(i) }
    }
    #[inline]
    pub fn get(&self, i: usize) -> u32 {
        self.word(i).load(Acquire)
    }
    #[inline]
    pub fn set(&self, i: usize, value: u32) {
        self.word(i).store(value, Release)
    }
    #[inline]
    pub fn bump(&self, i: usize) -> u32 {
        self.word(i).fetch_add(1, AcqRel).wrapping_add(1)
    }

    /// The launcher owns the only writer. Sequence zero is reserved for startup.
    pub fn publish(&self, pads: &[HCPad; 4], mask: u32, commands: u32) {
        assert!(self.owner);
        let next = self.get(COMMIT).checked_add(1).unwrap_or(2);
        fence(Release);
        let base = BANK + (next as usize & 1) * BANK_WORDS;
        self.set(base, commands);
        self.set(base + 1, mask & 15);
        let packets = pads.map(HCPad::pack);
        for (j, word) in packets.iter().flatten().enumerate() {
            self.word(base + 2 + j).store(*word, Relaxed)
        }
        self.set(COMMIT, next);
        self.bump(SEQ);
        self.set(COMMAND, commands);
        self.set(MASK, mask & 15);
        for (j, word) in packets.iter().flatten().enumerate() {
            self.word(INPUT + j).store(*word, Relaxed)
        }
        self.bump(SEQ);
    }
    #[inline]
    pub fn publication(&self) -> u32 {
        self.get(COMMIT)
    }
    #[inline]
    pub fn sample(&self, seat: usize) -> HCPad {
        self.packet(seat, false)
    }
    /// Acknowledge only a complete, unmuted sample read by the game.
    #[inline]
    pub fn game_sample(&self, seat: usize) -> HCPad {
        self.packet(seat, !self.owner)
    }
    #[inline]
    fn packet(&self, seat: usize, acknowledge: bool) -> HCPad {
        if seat >= 4 {
            return HCPad::default();
        }
        for _ in 0..4 {
            let ticket = self.get(COMMIT);
            let (count, first, flags, mask, at) = if ticket != 0 {
                let base = BANK + (ticket as usize & 1) * BANK_WORDS;
                (COMMIT, ticket, base, base + 1, base + 2)
            } else {
                let seq = self.get(SEQ);
                if seq & 1 != 0 {
                    std::hint::spin_loop();
                    continue;
                }
                (SEQ, seq, COMMAND, MASK, INPUT)
            };
            let active = self.get(mask) & (1 << seat) != 0 && self.get(flags) & (STOP | PAUSE) == 0;
            let pad = HCPad::unpack(std::array::from_fn(|i| {
                self.word(at + STRIDE * seat + i).load(Relaxed)
            }));
            fence(Acquire);
            if self.get(count) == first {
                if acknowledge && active && ticket != 0 {
                    self.set(READ_ACK + seat, ticket);
                }
                return if active { pad } else { HCPad::default() };
            }
        }
        HCPad::default()
    }
    pub fn metrics(&self) -> Metrics {
        Metrics {
            state: self.get(STATE) as i32,
            step: self.get(STEP) as i32,
            phase: self.get(PHASE) as i32,
            frames: self.get(FRAMES),
            percent: self.get(PERCENT),
            roster: self.get(ROSTER),
            pause_requests: self.get(MENU),
            fps10: self.get(FPS10),
            ready: self.get(STARTED),
            focus: self.get(FOCUS),
            age: self.get(SOURCE_AGE),
            sequence: self.get(PAD_SEQ),
            saved: self.get(SAVE_COMPLETED),
            save_result: self.get(SAVE_RESULT),
            paused: self.get(PAUSED),
            shot: self.get(SHOT_FINISHED),
            shot_frame: self.get(SHOT_FRAME),
        }
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        if self.owner {
            self.publish(&[HCPad::default(); 4], 0, STOP);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    fn demo(seat: usize, n: u16) -> HCPad {
        HCPad {
            buttons: n,
            lx: !n as i16,
            ly: seat as i16 + 1,
            rx: (n as i16).wrapping_mul(3),
            ry: -(seat as i16 + 5),
            left_trigger: n as u8,
            right_trigger: (n >> 8) as u8,
            ..Default::default()
        }
    }
    fn anonymous() -> Link {
        let l = Link {
            mapping: MmapMut::map_anon(BYTES).unwrap(),
            _file: None,
            owner: true,
        };
        l.reset(46, 4);
        l
    }
    #[test]
    fn roundtrip_and_legacy() {
        let link = anonymous();
        let pads = std::array::from_fn(|i| demo(i, 0xcab4));
        assert_eq!(
            pads[1].pack(),
            [0xcab4, 0x354bcab4, 0x601c_0002, -6i16 as u16 as u32]
        );
        for pad in pads {
            assert_eq!(HCPad::unpack(pad.pack()), pad);
        }
        link.publish(&pads, 15, 0);
        for (i, pad) in pads.into_iter().enumerate() {
            assert_eq!(link.sample(i), pad);
        }
        link.set(COMMIT, 0);
        assert_eq!(link.sample(2), pads[2]);
        link.set(SEQ, 3);
        assert_eq!(link.sample(2), HCPad::default());
        link.set(SEQ, 4);
        link.publish(&pads, 9, 0);
        assert_eq!(link.sample(1), HCPad::default());
        assert_eq!(link.sample(3), pads[3]);
        link.set(COMMIT, u32::MAX);
        link.publish(&pads, 15, 0);
        assert_eq!(link.get(COMMIT), 2);
        assert_eq!(link.sample(3), pads[3]);
        for command in [STOP, PAUSE, STOP | PAUSE] {
            link.publish(&pads, 15, command);
            assert_eq!(link.sample(3), HCPad::default());
        }
    }
    #[test]
    fn competition() {
        let path = std::env::temp_dir().join(format!(
            "halo-wire-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("pads.dat");
        let owner = Link::create(&file, 123, 4).unwrap();
        assert!(Link::create(&file, 456, 4).is_err());
        assert!(Link::attach(&file, 456, 4).is_err());
        assert!(Link::attach(&file, 123, 3).is_err());
        let peer = Link::attach(&file, 123, 4).unwrap();
        assert_eq!(owner.metrics().state, -1);
        assert_eq!(owner.metrics().step, -1);
        assert_eq!(owner.metrics().ready, 1);
        owner.publish(&[demo(0, 37); 4], 15, 0);
        assert_eq!(peer.sample(0), demo(0, 37));
        assert_eq!(owner.get(READ_ACK), 0);
        assert_eq!(peer.game_sample(1), demo(0, 37));
        assert_eq!(owner.get(READ_ACK + 1), owner.publication());
        assert_eq!(owner.get(READ_ACK), 0);
        let accepted = owner.publication();
        owner.publish(&[demo(0, 100); 4], 15, PAUSE);
        assert_eq!(peer.game_sample(1), HCPad::default());
        assert_eq!(owner.get(READ_ACK + 1), accepted);
        drop(owner);
        assert_eq!(peer.get(COMMAND), STOP);
        assert!(!peer.sample(0).active());
        drop(peer);
        let alias = path.join("other");
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        assert!(Link::create(&alias, 111, 3).is_err());
        std::fs::remove_file(&alias).unwrap();
        std::fs::hard_link(&file, &alias).unwrap();
        assert!(Link::create(&file, 111, 3).is_err());
        for item in [alias, file] {
            std::fs::remove_file(item).unwrap()
        }
        std::fs::remove_dir(&path).unwrap();
    }
    #[test]
    fn only_before_the_first_frame_and_only_by_the_owner() {
        let mut owner = anonymous();
        owner.set(STARTED, 1);
        owner.set(STATE, 0);
        owner.set(STEP, 5);
        owner.set(PADS_ACTIVE, 8);
        owner.publish(&[demo(0, 99); 4], 15, 0);
        assert!(!owner.retry_loading(45, 4));
        assert!(!owner.retry_loading(46, 2));
        owner.owner = false;
        assert!(!owner.retry_loading(46, 4));
        owner.owner = true;
        for (key, value) in [
            (FRAMES, 1),
            (COMMAND, STOP),
            (COMMAND, PAUSE),
            (STATE, 9),
            (STEP, 3),
            (STARTED, 0),
        ] {
            let old = owner.get(key);
            owner.set(key, value);
            assert!(!owner.retry_loading(46, 4));
            owner.set(key, old);
            assert_eq!(owner.get(PADS_ACTIVE), 8);
        }
        assert!(owner.retry_loading(46, 4));
        assert_eq!(owner.get(SEATS), 4);
        assert_eq!(owner.get(NONCE), 46);
        assert_eq!(owner.get(PADS_ACTIVE), 0);
        assert_eq!(owner.get(STARTED), 0);
        assert_eq!(owner.metrics().step, -1);
        assert!(!owner.retry_loading(46, 4));
        for i in 0..4 {
            assert_eq!(owner.sample(i), HCPad::default());
        }
    }
    #[test]
    fn concurrent() {
        use std::sync::atomic::AtomicBool;
        let link = anonymous();
        let count = if cfg!(debug_assertions) {
            100_000
        } else {
            2_000_000
        };
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in 1..=count {
                    link.publish(&std::array::from_fn(|i| demo(i, n as u16)), 15, 0)
                }
                done.store(true, Release)
            });
            let mut samples = 0usize;
            let mut tries = 0usize;
            while !done.load(Acquire) {
                let seat = tries % 4;
                let pad = link.sample(seat);
                if pad.active() {
                    assert_eq!(pad, demo(seat, pad.buttons));
                    samples += 1;
                }
                tries += 1;
            }
            assert!(samples > 0);
            eprintln!(
                "{count} four-seat publications, {samples} concurrent active reads without a torn packet."
            );
        });
        assert_eq!(link.get(SEQ), 2 * count);
        for i in 0..4 {
            assert_eq!(link.sample(i), demo(i, count as u16));
        }
    }
}
