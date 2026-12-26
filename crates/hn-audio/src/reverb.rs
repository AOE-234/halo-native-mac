//! The effect behind `CreateAudioReverb`.
//!
//! **Our own reverb, not a copy of Microsoft's.** It takes the same 57 bytes of settings and follows what Microsoft
//! documents for them, so decay time, levels, delays and tone are what the game asks for. The sound of the tail between
//! those is ours, and nobody has compared it with the original yet (P5.1's recordings do). Four settings change nothing
//! here: PositionLeft, PositionRight and the two PositionMatrix values.
//!
//! Inside: the sound goes through a tone filter and a delay; four early echoes come straight from the delay; the late
//! part is eight feedback delays that feed each other.
use crate::guest::read;

/// Bytes of `XAUDIO2FX_REVERB_PARAMETERS`, packed.
pub const PARAMETER_BYTES: usize = 57;
const LINES: usize = 8;
/// Feedback delays in milliseconds for the largest room, with no common factors at any usual rate.
const LINE_MS: [f32; LINES] = [59.3, 67.1, 71.9, 79.7, 83.9, 92.3, 97.1, 104.9];
/// Echoes: milliseconds after the first for the largest room, and level.
const ECHOES: [(f32, f32); 4] = [(0.0, 0.8), (13.7, 0.6), (24.1, 0.5), (37.3, 0.4)];
const SMEAR_MS: [f32; 2] = [5.3, 8.9];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// 0 to 1.
    wet: f32,
    reflections_ms: f32,
    reverb_ms: f32,
    rear_ms: f32,
    early_diffusion: f32,
    late_diffusion: f32,
    /// Decibels and hertz.
    low_shelf: (f32, f32),
    high_shelf: (f32, f32),
    room_hertz: f32,
    room_db: f32,
    room_high_db: f32,
    reflections_db: f32,
    reverb_db: f32,
    decay: f32,
    density: f32,
    size: f32,
    late: bool,
}

impl Settings {
    /// `None` for values XAudio2 does not allow.
    ///
    /// # Safety
    /// [`PARAMETER_BYTES`] at `at`.
    pub unsafe fn read(at: u64) -> Option<Self> {
        // SAFETY: the caller's promise, and every place is below 57.
        let float = |offset: u64| unsafe { read::<f32>(at + offset) };
        let byte = |offset: u64| f32::from(unsafe { read::<u8>(at + offset) });
        let whole = |offset: u64| unsafe { read::<u32>(at + offset) };
        let within = |v: f32, low: f32, high: f32| (low..=high).contains(&v);
        let good = within(float(0), 0.0, 100.0)
            && whole(4) <= 300
            && within(byte(8), 0.0, 85.0)
            && within(byte(9), 0.0, 5.0)
            && within(byte(10), 0.0, 5.0)
            && (11..15).all(|n| within(byte(n), 0.0, 30.0))
            && within(byte(15), 0.0, 15.0)
            && within(byte(16), 0.0, 15.0)
            && within(byte(17), 0.0, 12.0)
            && within(byte(18), 0.0, 9.0)
            && within(byte(19), 0.0, 8.0)
            && within(byte(20), 0.0, 14.0)
            && within(float(21), 20.0, 20_000.0)
            && within(float(25), -100.0, 0.0)
            && within(float(29), -100.0, 0.0)
            && within(float(33), -100.0, 20.0)
            && within(float(37), -100.0, 20.0)
            && within(float(41), 0.1, f32::MAX)
            && within(float(45), 0.0, 100.0)
            && within(float(49), 1.0, 100.0);
        good.then(|| Self {
            wet: float(0) / 100.0,
            reflections_ms: whole(4) as f32,
            reverb_ms: byte(8),
            rear_ms: byte(9),
            early_diffusion: byte(15) / 15.0,
            late_diffusion: byte(16) / 15.0,
            low_shelf: (byte(17) - 8.0, 50.0 + 50.0 * byte(18)),
            high_shelf: (byte(19) - 8.0, 1000.0 + 500.0 * byte(20)),
            room_hertz: float(21),
            room_db: float(25),
            room_high_db: float(29),
            reflections_db: float(33),
            reverb_db: float(37),
            decay: float(41),
            density: float(45) / 100.0,
            size: float(49) / 100.0,
            late: whole(53) == 0,
        })
    }
}

impl Default for Settings {
    /// `XAUDIO2FX_REVERB_DEFAULT_*`.
    fn default() -> Self {
        Self {
            wet: 1.0,
            reflections_ms: 5.0,
            reverb_ms: 5.0,
            rear_ms: 5.0,
            early_diffusion: 8.0 / 15.0,
            late_diffusion: 8.0 / 15.0,
            low_shelf: (0.0, 250.0),
            high_shelf: (0.0, 3000.0),
            room_hertz: 5000.0,
            room_db: 0.0,
            room_high_db: 0.0,
            reflections_db: 0.0,
            reverb_db: 0.0,
            decay: 1.0,
            density: 1.0,
            size: 1.0,
            late: true,
        }
    }
}

fn gain(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

#[derive(Debug)]
struct Delay {
    sound: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(frames: usize) -> Self {
        Self {
            sound: vec![0.0; frames + 1],
            at: 0,
        }
    }
    /// What was put in `frames` ago. Ask before [`put`](Self::put); 0 is the one put in last.
    #[inline]
    fn ago(&self, frames: usize) -> f32 {
        let len = self.sound.len();
        let back = self.at + len - 1 - frames.min(len - 1);
        self.sound[if back >= len { back - len } else { back }]
    }
    #[inline]
    fn put(&mut self, sample: f32) {
        self.sound[self.at] = sample;
        self.at += 1;
        if self.at == self.sound.len() {
            self.at = 0;
        }
    }
    /// Smears a click without changing the tone.
    #[inline]
    fn smear(&mut self, sample: f32, strength: f32) -> f32 {
        let old = self.ago(self.sound.len() - 2);
        let new = sample + strength * old;
        self.put(new);
        old - strength * new
    }
}

/// Splits a sound at one frequency.
#[derive(Clone, Copy, Debug, Default)]
struct Split {
    share: f32,
    low: f32,
}
impl Split {
    fn at(&mut self, hertz: f32, rate: f32) {
        self.share = 1.0 - (-std::f32::consts::TAU * hertz.min(rate * 0.45) / rate).exp();
    }
    #[inline]
    fn run(&mut self, sample: f32) -> (f32, f32) {
        self.low += self.share * (sample - self.low);
        (self.low, sample - self.low)
    }
}

#[derive(Debug)]
pub struct Reverb {
    rate: f32,
    settings: Settings,
    before: Delay,
    lines: [Delay; LINES],
    lengths: [usize; LINES],
    feedback: [f32; LINES],
    echoes: [(usize, f32); 4],
    smear: [Delay; 2],
    room: Split,
    low: [Split; 2],
    high: [Split; 2],
    rear: [Delay; 2],
}

impl Reverb {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        let frames = |ms: f32| (ms * rate / 1000.0).ceil() as usize;
        let mut reverb = Self {
            rate,
            settings: Settings::default(),
            before: Delay::new(frames(300.0 + 85.0 + 40.0)),
            lines: LINE_MS.map(|ms| Delay::new(frames(ms))),
            lengths: [0; LINES],
            feedback: [0.0; LINES],
            echoes: [(0, 0.0); 4],
            smear: SMEAR_MS.map(|ms| Delay::new(frames(ms))),
            room: Split::default(),
            low: Default::default(),
            high: Default::default(),
            rear: [0, 1].map(|_| Delay::new(frames(5.0))),
        };
        reverb.set(Settings::default());
        reverb
    }

    pub fn set(&mut self, settings: Settings) {
        let frames = |ms: f32| (ms * self.rate / 1000.0).round() as usize;
        // A small room still has a tail: the feedback delays go down to a third.
        let scale = 0.33 + 0.67 * settings.size;
        for (n, ms) in LINE_MS.iter().enumerate() {
            self.lengths[n] = frames(ms * scale).max(2) - 1;
            // 60 dB quieter after the decay time.
            self.feedback[n] = 10.0f32.powf(-3.0 * ms * scale / 1000.0 / settings.decay);
        }
        for (echo, (ms, level)) in self.echoes.iter_mut().zip(ECHOES) {
            *echo = (
                frames(settings.reflections_ms + ms * settings.size),
                level * gain(settings.reflections_db),
            );
        }
        self.room.at(settings.room_hertz, self.rate);
        self.low
            .iter_mut()
            .for_each(|s| s.at(settings.low_shelf.1, self.rate));
        self.high
            .iter_mut()
            .for_each(|s| s.at(settings.high_shelf.1, self.rate));
        self.settings = settings;
    }

    /// Whether these numbers of channels are ones XAudio2's reverb takes.
    pub fn takes(from: usize, to: usize, rate: u32) -> bool {
        matches!((from, to), (1, 1) | (1, 2) | (2, 2) | (1 | 2, 4 | 6))
            && (20_000..=48_000).contains(&rate)
    }

    pub fn run(
        &mut self,
        from: &[f32],
        from_channels: usize,
        to: &mut Vec<f32>,
        to_channels: usize,
    ) {
        let s = self.settings;
        let (room, room_high) = (gain(s.room_db), gain(s.room_db + s.room_high_db));
        let late_from = (((s.reflections_ms + s.reverb_ms) * self.rate / 1000.0) as usize).max(1);
        let late_level = if s.late { gain(s.reverb_db) } else { 0.0 };
        let (low, high) = (gain(s.low_shelf.0), gain(s.high_shelf.0));
        let smear = 0.7 * s.late_diffusion * (0.5 + 0.5 * s.density);
        let rear = (s.rear_ms * self.rate / 1000.0) as usize;
        to.clear();
        for frame in from.chunks_exact(from_channels) {
            let whole = frame.iter().sum::<f32>() / from_channels as f32;
            let (deep, bright) = self.room.run(whole);
            self.before.put(room * deep + room_high * bright);

            let mut early = [0.0; 2];
            for (n, (ago, level)) in self.echoes.into_iter().enumerate() {
                let echo = level * self.before.ago(ago);
                // The more diffusion, the more evenly each echo is on both sides.
                early[n % 2] += echo;
                early[(n + 1) % 2] += echo * s.early_diffusion;
            }

            let mut sound = self.before.ago(late_from);
            for delay in &mut self.smear {
                sound = delay.smear(sound, smear);
            }
            let mut out = [0.0; LINES];
            for (n, line) in self.lines.iter().enumerate() {
                out[n] = line.ago(self.lengths[n]) * self.feedback[n];
            }
            // Every line gets a mix of all that keeps the total energy as it is.
            let shared = out.iter().sum::<f32>() * (2.0 / LINES as f32);
            for (n, line) in self.lines.iter_mut().enumerate() {
                line.put(sound + out[n] - shared);
            }
            let mut wet = [0.0; 2];
            for (side, wet) in wet.iter_mut().enumerate() {
                let late = (out[side] - out[side + 2] + out[side + 4] - out[side + 6]) * 0.5;
                let (deep, rest) = self.low[side].run(late);
                let (middle, bright) = self.high[side].run(rest);
                *wet = early[side] + late_level * (deep * low + middle + bright * high);
            }

            for channel in 0..to_channels {
                let dry = match (from_channels, to_channels) {
                    (1, 1) | (1, 2) => frame[0],
                    _ => frame.get(channel).copied().unwrap_or(0.0),
                };
                let wet = match (channel, to_channels) {
                    (_, 1) => (wet[0] + wet[1]) * 0.5,
                    (2, 6) => (wet[0] + wet[1]) * 0.5,
                    (3, 6) => 0.0,
                    (c, 4 | 6) if c >= 2 => {
                        let delay = &mut self.rear[c % 2];
                        delay.put(wet[c % 2]);
                        delay.ago(rear)
                    }
                    (c, _) => wet[c % 2],
                };
                to.push(dry * (1.0 - s.wet) + wet * s.wet);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's kind of settings: a decay time and a room, everything else as usual.
    fn bytes(decay: f32, size: f32) -> [u8; PARAMETER_BYTES] {
        let mut b = [0; PARAMETER_BYTES];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, &100.0f32.to_le_bytes());
        put(4, &5u32.to_le_bytes());
        put(8, &[5, 5, 5, 6, 6, 27, 27, 8, 8, 8, 4, 8, 4]);
        for (n, v) in [5000.0f32, 0.0, 0.0, 0.0, 0.0, decay, 100.0, size]
            .into_iter()
            .enumerate()
        {
            put(21 + 4 * n, &v.to_le_bytes());
        }
        b
    }

    fn level(sound: &[f32]) -> f32 {
        (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
    }

    #[test]
    fn the_usual_settings_are_the_usual_bytes() {
        let b = bytes(1.0, 100.0);
        // SAFETY: 57 bytes.
        assert_eq!(
            unsafe { Settings::read(b.as_ptr() as u64) },
            Some(Settings::default())
        );
        let mut bad = b;
        bad[8] = 86;
        // SAFETY: 57 bytes.
        assert_eq!(unsafe { Settings::read(bad.as_ptr() as u64) }, None);
    }

    #[test]
    fn a_tail_is_60_db_down_after_its_decay_time() {
        for (decay, size) in [(0.5, 20.0), (1.5, 100.0), (4.0, 60.0)] {
            let mut reverb = Reverb::new(48_000);
            // SAFETY: 57 bytes.
            reverb.set(unsafe { Settings::read(bytes(decay, size).as_ptr() as u64) }.unwrap());
            // Noise, so that the level does not hang on one tone.
            let mut seed = 1u32;
            let mut noise = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 8_388_608.0 - 1.0
            };
            let burst: Vec<f32> = (0..48_000).map(|_| noise()).collect();
            let (mut out, mut tail) = (Vec::new(), Vec::new());
            reverb.run(&burst, 1, &mut out, 1);
            reverb.run(&vec![0.0; (decay * 48_000.0) as usize], 1, &mut tail, 1);
            let window = 4800;
            let (first, last) = (
                level(&tail[2400..][..window]),
                level(&tail[tail.len() - window..]),
            );
            let db = 20.0 * (last / first).log10();
            let passed = (tail.len() - window - 2400) as f32 / 48_000.0;
            let wanted = -60.0 * passed / decay;
            assert!(
                (db - wanted).abs() < 0.12 * wanted.abs() + 2.0,
                "{decay} s: {db} dB, not {wanted}"
            );
            assert!(out.iter().all(|s| s.abs() < 8.0));
        }
    }

    #[test]
    fn dry_sound_passes_and_all_channel_layouts_work() {
        let mut b = bytes(1.0, 100.0);
        b[..4].copy_from_slice(&0.0f32.to_le_bytes());
        for (from, to) in [(1, 1), (1, 2), (2, 2), (1, 4), (2, 6)] {
            assert!(Reverb::takes(from, to, 48_000));
            let mut reverb = Reverb::new(48_000);
            // SAFETY: 57 bytes.
            reverb.set(unsafe { Settings::read(b.as_ptr() as u64) }.unwrap());
            let sound: Vec<f32> = (0..480 * from).map(|n| n as f32 / 1000.0).collect();
            let mut out = Vec::new();
            reverb.run(&sound, from, &mut out, to);
            assert_eq!(out.len(), 480 * to);
            assert!(
                sound
                    .chunks(from)
                    .zip(out.chunks(to))
                    .all(|(a, b)| a[0] == b[0])
            );
        }
        assert!(!Reverb::takes(6, 6, 48_000) && !Reverb::takes(1, 1, 96_000));
    }
}
