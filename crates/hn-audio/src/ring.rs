//! The queue between the mixer, which holds the turn, and whoever plays the sound, which never asks for it.
//!
//! One writer and one reader, no locks. [`Ring::render`] is the one function that takes sound out: Core Audio's callback,
//! the silent output and the offline output all call it, so a muted run takes the same path as one that is heard.
use crate::report::Stats;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
};

/// How far the reader is, at a moment of the shared clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Frames taken out before the callback at `at`.
    pub frames: u64,
    pub at: u64,
}

static VOLUME: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

/// Linear output gain for the next device callback. 0 mutes and 1 is full volume.
pub fn set_user_volume(gain: f32) {
    VOLUME.store(
        if gain.is_finite() {
            gain.clamp(0., 1.)
        } else {
            0.
        }
        .to_bits(),
        Relaxed,
    );
}

/// What [`set_user_volume`] set last.
pub fn user_volume() -> f32 {
    f32::from_bits(VOLUME.load(Relaxed))
}

const FADE: u32 = 32;
/// A reader that comes back after this long, in nanoseconds, was away: other headphones, or a Mac that slept.
const AWAY: u64 = 100_000_000;
pub struct Ring {
    // Reader-owned. Keep the last sample across callbacks, even for a completely empty pull.
    last: [AtomicU32; MOST_CHANNELS],
    fade_out: AtomicU32,
    fade_in: AtomicU32,
    /// Bits of the samples. Relaxed atomics are ordinary loads and stores on this processor.
    samples: Box<[AtomicU32]>,
    capacity: u64,
    channels: usize,
    rate: u32,
    written: AtomicU64,
    read: AtomicU64,
    /// Writer-owned: what lies before this frame is not wanted any more. See [`Ring::clear`].
    skip: AtomicU64,
    /// When the reader last came, on the shared clock. 0 before the first time.
    asked: AtomicU64,
    /// Frames that have to be waiting before the first one is played, and that are kept when the reader was away.
    prefill: u64,
    playing: AtomicBool,
    /// Off while the game has stopped the engine: an empty ring is no gap then.
    fed: AtomicBool,
    largest_pull: AtomicU32,
    /// `Reading`, guarded by a counter that is odd while it changes.
    reading: [AtomicU64; 3],
    stats: Arc<Stats>,
}

impl Ring {
    pub fn new(channels: usize, rate: u32, prefill: u64, stats: Arc<Stats>) -> Self {
        // A quarter of a second, far more than is ever kept waiting.
        Self::with_room(
            channels,
            rate,
            prefill,
            u64::from(rate / 4).max(4 * prefill),
            stats,
        )
    }
    /// With room for at least so many frames.
    pub fn with_room(
        channels: usize,
        rate: u32,
        prefill: u64,
        room: u64,
        stats: Arc<Stats>,
    ) -> Self {
        let capacity = room.next_power_of_two();
        Self {
            last: [const { AtomicU32::new(0) }; MOST_CHANNELS],
            fade_out: AtomicU32::new(0),
            fade_in: AtomicU32::new(0),
            samples: (0..capacity as usize * channels)
                .map(|_| AtomicU32::new(0))
                .collect(),
            capacity,
            channels,
            rate,
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            skip: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            prefill,
            playing: AtomicBool::new(false),
            fed: AtomicBool::new(true),
            largest_pull: AtomicU32::new(0),
            reading: [const { AtomicU64::new(0) }; 3],
            stats,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    /// The next frame to be played.
    fn next(&self) -> u64 {
        self.read.load(Acquire).max(self.skip.load(Acquire))
    }
    /// Frames waiting to be played.
    pub fn waiting(&self) -> u64 {
        // In this order: `written` is then never behind `next`, whichever thread asks.
        let next = self.next();
        self.written.load(Acquire) - next
    }
    pub fn prefill(&self) -> u64 {
        self.prefill
    }
    /// The reader may still be at a frame that is skipped, so its place only comes free when the reader has gone on.
    pub fn room(&self) -> u64 {
        let read = self.read.load(Acquire);
        self.capacity - (self.written.load(Acquire) - read)
    }
    /// Writer only: nothing that waits now is played any more.
    pub fn clear(&self) {
        self.skip.store(self.written.load(Relaxed), Release);
    }
    /// When the reader last asked for sound, whether there was any or not.
    pub fn last_asked(&self) -> u64 {
        self.asked.load(Relaxed)
    }
    pub fn written(&self) -> u64 {
        self.written.load(Acquire)
    }
    pub fn largest_pull(&self) -> u32 {
        self.largest_pull.load(Relaxed)
    }

    /// Tells the reader whether sound is meant to be coming.
    pub fn set_fed(&self, fed: bool) {
        self.fed.store(fed, Release);
    }

    fn samples_from(&self, frame: u64) -> impl Iterator<Item = &AtomicU32> {
        let first = (frame % self.capacity) as usize * self.channels;
        let (start, end) = self.samples.split_at(first);
        end.iter().chain(start)
    }

    /// Writer only. False, with nothing written, if there is no room.
    pub fn push(&self, frames: &[f32]) -> bool {
        let count = (frames.len() / self.channels) as u64;
        if self.room() < count {
            return false;
        }
        let at = self.written.load(Relaxed);
        for (to, from) in self.samples_from(at).zip(frames) {
            to.store(from.to_bits(), Relaxed);
        }
        self.written.store(at + count, Release);
        self.stats.wrote(count, frames);
        true
    }

    /// Reader only. Fills `out`, which has `out_channels` a frame, with the next sound, and with silence where there is
    /// none. `at` is the moment this piece belongs to. Never waits, locks or asks for memory.
    pub fn render(&self, out: &mut [f32], out_channels: usize, at: u64) {
        self.read_frames(out, out_channels, at, 1.0);
    }

    fn read_frames(&self, out: &mut [f32], out_channels: usize, at: u64, gain: f32) -> usize {
        let wanted = (out.len() / out_channels) as u64;
        self.largest_pull.fetch_max(wanted as u32, Relaxed);
        let before = self.asked.swap(at, Relaxed);
        let mut read = self.next();
        // What has piled up while nobody listened is over. Played, it would keep all sound that much too late. Also when
        // a device is slow to begin. A ring without a cushion (`line.rs`) holds only what its game wants to wait.
        let away = before == 0 || at.saturating_sub(before) > AWAY;
        let written = self.written.load(Acquire);
        if away && self.prefill > wanted && written - read > 2 * self.prefill {
            read = written - self.prefill;
        }
        if read != self.read.load(Relaxed) {
            self.read.store(read, Release);
            self.fade_in.store(FADE, Relaxed);
        }
        let waiting = written - read;
        if !self.playing.load(Relaxed) && waiting < self.prefill {
            out.fill(0.0);
            return 0;
        }
        let turn = self.reading[0].load(Relaxed);
        self.reading[0].store(turn + 1, Relaxed);
        std::sync::atomic::fence(Release);
        self.reading[1].store(read, Relaxed);
        self.reading[2].store(at, Relaxed);
        self.reading[0].store(turn + 2, Release);
        self.playing.store(true, Release);

        let take = wanted.min(waiting);
        let mut from = self.samples_from(read);
        let mut frame = [0.0f32; MOST_CHANNELS];
        let frame = &mut frame[..self.channels];
        let mut frames = out.chunks_exact_mut(out_channels);
        for to in frames.by_ref().take(take as usize) {
            for (sample, bits) in frame.iter_mut().zip(&mut from) {
                *sample = f32::from_bits(bits.load(Relaxed));
            }
            fold(frame, to, gain);
        }
        frames.for_each(|to| to.fill(0.0));
        self.read.store(read + take, Release);
        if take < wanted {
            // Not on again before the usual amount is waiting, or the next late pass would be a gap too.
            self.playing.store(false, Release);
            if self.fed.load(Acquire) {
                self.stats.gaps.fetch_add(1, Relaxed);
            }
        }
        take as usize
    }

    /// Apply gain after mixing, including to audio that was already queued.
    pub fn render_output(&self, out: &mut [f32], channels: usize, at: u64) {
        let gain = f32::from_bits(VOLUME.load(Relaxed));
        let take = self.read_frames(out, channels, at, gain);
        let (sound, gap) = out.split_at_mut(take * channels);
        let mut up = self.fade_in.load(Relaxed);
        let mut down = self.fade_out.load(Relaxed);
        for frame in sound.chunks_exact_mut(channels).take(up as usize) {
            up = up.saturating_sub(1);
            let level = (FADE - up) as f32 / FADE as f32;
            for x in frame {
                *x *= level;
            }
        }
        if let Some(frame) = sound.rchunks_exact(channels).next() {
            for (last, x) in self.last.iter().zip(frame) {
                last.store(x.to_bits(), Relaxed);
            }
            down = FADE;
        }
        if !gap.is_empty() && (take != 0 || self.read.load(Relaxed) != 0) {
            up = FADE;
            for frame in gap.chunks_exact_mut(channels).take(down as usize) {
                down -= 1;
                for (x, last) in frame.iter_mut().zip(&self.last) {
                    *x = f32::from_bits(last.load(Relaxed)) * down as f32 / FADE as f32;
                }
            }
        }
        self.fade_in.store(up, Relaxed);
        self.fade_out.store(down, Relaxed);
    }

    /// Where the reader was at its last callback. `None` while nothing is played.
    pub fn reading(&self) -> Option<Reading> {
        loop {
            if !self.playing.load(Acquire) {
                return None;
            }
            let before = self.reading[0].load(Acquire);
            let reading = Reading {
                frames: self.reading[1].load(Relaxed),
                at: self.reading[2].load(Relaxed),
            };
            std::sync::atomic::fence(Acquire);
            if before.is_multiple_of(2) && self.reading[0].load(Relaxed) == before {
                return Some(reading);
            }
            std::hint::spin_loop();
        }
    }
}

/// The most channels the last voice may have: 7.1.
pub const MOST_CHANNELS: usize = 8;
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// One frame for an output with at least as many channels, or folded down to stereo: front, 0.707 of the centre and of
/// each surround channel. The bass channel is left out, as is usual for stereo. What is too loud is cut at full level.
fn fold(from: &[f32], to: &mut [f32], gain: f32) {
    if to.len() > 2 && to.len() != from.len() {
        to[2..].fill(0.);
    }
    match (from, &mut *to) {
        (&[mono], [left, right, ..]) => (*left, *right) = (mono, mono),
        (_, to) if to.len() >= from.len() => to[..from.len()].copy_from_slice(from),
        (_, [mono]) => *mono = from.iter().sum::<f32>() / from.len() as f32,
        (&[l, r, back_l, back_r], [left, right, ..]) => {
            *left = l + HALF_POWER * back_l;
            *right = r + HALF_POWER * back_r;
        }
        (&[l, r, centre, _bass, ref others @ ..], [left, right, ..]) => {
            *left = l + HALF_POWER * (centre + others.iter().step_by(2).sum::<f32>());
            *right = r + HALF_POWER * (centre + others.iter().skip(1).step_by(2).sum::<f32>());
        }
        (from, to) => to.copy_from_slice(&from[..to.len()]),
    }
    for sample in to {
        *sample = if sample.is_finite() {
            (*sample * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(channels: usize, prefill: u64) -> (Ring, Arc<Stats>) {
        let stats = Arc::new(Stats::default());
        (Ring::new(channels, 48_000, prefill, stats.clone()), stats)
    }

    #[test]
    fn nonfinite_audio_and_recovery() {
        let (ring, _) = ring(1, 0);
        let mut samples = [0.; 64];
        ring.push(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.]);
        ring.render_output(&mut samples, 1, 0);
        assert_eq!(samples[..4], [0., 0., 0., 1.]);
        for i in 0..32 {
            assert_eq!(samples[4 + i], (31 - i) as f32 / 32.);
        }
        ring.push(&[1.; 64]);
        ring.render_output(&mut samples, 1, 0);
        for (i, &sample) in samples.iter().enumerate().take(32) {
            assert_eq!(sample, (i + 1) as f32 / 32.);
        }
    }

    #[test]
    fn sound_comes_out_in_order_across_the_end_of_the_ring() {
        let (ring, stats) = ring(2, 0);
        let (mut next, mut expected) = (0u32, 0u32);
        for _ in 0..200 {
            let block: Vec<f32> = (0..960).map(|i| (next + i) as f32 / 1e6).collect();
            next += 960;
            assert!(ring.push(&block));
            let mut out = [0.0; 960];
            ring.render(&mut out, 2, 0);
            for sample in out {
                assert_eq!(sample, expected as f32 / 1e6);
                expected += 1;
            }
        }
        assert_eq!(stats.gaps.load(Relaxed), 0);
    }

    #[test]
    fn a_full_ring_refuses_and_an_empty_one_counts_a_gap() {
        let (ring, stats) = ring(1, 480);
        let mut out = [1.0; 512];
        ring.render(&mut out, 1, 5);
        assert_eq!((out, ring.reading()), ([0.0; 512], None));
        assert_eq!(stats.gaps.load(Relaxed), 0, "nothing has started");
        while ring.push(&[0.5; 480]) {}
        assert!(ring.room() < 480);
        while ring.waiting() >= 512 {
            let read = ring.written() - ring.waiting();
            ring.render(&mut out, 1, 7);
            assert_eq!(
                ring.reading(),
                Some(Reading {
                    frames: read,
                    at: 7
                })
            );
        }
        let left = ring.waiting() as usize;
        ring.render(&mut out, 1, 9);
        assert_eq!(stats.gaps.load(Relaxed), 1);
        assert!(out[..left].iter().all(|&s| s == 0.5) && out[left..].iter().all(|&s| s == 0.0));
        assert_eq!(ring.reading(), None);
        ring.push(&[0.5; 479]);
        ring.render(&mut out, 1, 10);
        assert_eq!(
            (out, ring.waiting()),
            ([0.0; 512], 479),
            "not before 480 are waiting"
        );
        ring.set_fed(false);
        ring.push(&[0.5]);
        ring.render(&mut out, 1, 11);
        assert_eq!(stats.gaps.load(Relaxed), 1, "stopped on purpose");
    }

    /// R21-01: a second without headphones, while the mixer goes on.
    #[test]
    fn what_piled_up_while_the_device_was_away_is_not_played() {
        const SECOND: u64 = 1_000_000_000;
        for began in [true, false] {
            let (ring, _) = ring(1, 1952);
            let mut out = [0.0; 512];
            if began {
                ring.push(&[0.5; 1952]);
                ring.render(&mut out, 1, SECOND);
            }
            while ring.push(&[0.25; 480]) {}
            ring.push(&vec![0.75; ring.room() as usize]);
            let full = ring.written();
            ring.render(&mut out, 1, 2 * SECOND);
            assert_eq!(ring.waiting(), 1952 - 512);
            let reading = ring.reading().unwrap();
            assert_eq!((reading.frames, reading.at), (full - 1952, 2 * SECOND));
            // A callback that is only late plays on where it was.
            ring.push(&[0.25; 5000]);
            ring.render(&mut out, 1, 2 * SECOND + 90_000_000);
            assert_eq!(ring.waiting(), 1952 - 512 + 5000 - 512);
        }
    }

    #[test]
    fn a_cleared_ring_plays_only_what_is_written_afterwards() {
        let (ring, stats) = ring(1, 1);
        assert!(ring.push(&[0.5; 1000]));
        let mut out = [9.0; 100];
        ring.render(&mut out, 1, 3);
        assert_eq!(
            (out, ring.waiting(), ring.last_asked()),
            ([0.5; 100], 900, 3)
        );
        ring.clear();
        assert_eq!(ring.waiting(), 0);
        assert_eq!(
            ring.written() - ring.waiting(),
            1000,
            "all of it counts as played"
        );
        assert!(ring.push(&[0.25; 50]));
        ring.render(&mut out, 1, 4);
        assert_eq!(out[..50], [0.25; 50]);
        assert_eq!(out[50..], [0.0; 50]);
        assert_eq!((ring.waiting(), stats.gaps.load(Relaxed)), (0, 1));
    }

    #[test]
    fn surround_folds_to_stereo_and_stays_whole_on_surround() {
        let mut stereo = [9.0; 2];
        fold(&[0.1, 0.2, 0.3, 0.9, 0.05, 0.06], &mut stereo, 1.0);
        assert!((stereo[0] - (0.1 + HALF_POWER * 0.35)).abs() < 1e-6);
        assert!((stereo[1] - (0.2 + HALF_POWER * 0.36)).abs() < 1e-6);
        fold(&[0.9, -0.9, 0.9, 0.0, 0.0, -0.9], &mut stereo, 1.0);
        assert_eq!(stereo, [1.0, -0.9]);
        // User volume is applied before clamping so headroom above 1.0 is preserved at lower volume.
        fold(&[1.25, -1.25], &mut stereo, 0.8);
        assert_eq!(stereo, [1.0, -1.0]);
        fold(&[f32::NAN, f32::INFINITY], &mut stereo, 0.8);
        assert_eq!(stereo, [0.0, 0.0]);
        let six = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        let mut eight = [9.0; 8];
        fold(&six, &mut eight, 1.0);
        assert_eq!((&eight[..6], &eight[6..]), (&six[..], &[0.0; 2][..]));
        fold(&[0.25], &mut stereo, 1.0);
        assert_eq!(stereo, [0.25; 2]);
    }
}
