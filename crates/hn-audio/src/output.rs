//! Where the mixed sound goes.
//!
//! * [`AudioOutput::Speakers`]: the Mac's output device.
//! * [`AudioOutput::Silent`] (`--mute`): a thread of ours that calls the ring exactly as a device would, 512 frames at a
//!   time at 48 kHz, and throws the samples away. No device is opened. Everything before that point is the same.
//! * Offline: nobody calls, and the caller of [`crate::Offline`] takes the passes itself.
use crate::{
    clock,
    coreaudio::{Fresh, Kind, Unit},
    report::{PASSES_A_SECOND, Stats},
    ring::Ring,
};
use hn_abi::{HostResult, services::AudioOutput};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    thread::JoinHandle,
};

/// Sound kept waiting beyond what one pass and one callback need, in milliseconds: how long the turn may be kept from
/// the mixer before there is a gap.
pub const CUSHION_MS: u32 = 20;
const SILENT_PULL: u32 = 512;

fn prefill(rate: u32, pull: u32) -> u64 {
    u64::from(rate / PASSES_A_SECOND + pull + rate * CUSHION_MS / 1000)
}

pub(crate) struct Output {
    pub ring: Arc<Ring>,
    player: Player,
    /// Frames a callback was expected to take when `ring` was made.
    pull: u32,
}

enum Player {
    Silent { _device: Silent },
    Speakers { unit: Unit, whole: bool },
    Offline,
}

#[derive(Clone, Copy)]
pub(crate) struct Probe {
    pub min_pull: u32,
    // None when a larger pull alone requires reopening.
    whole: Option<bool>,
}

impl Probe {
    pub fn needs_reopen(self, channels: usize) -> bool {
        let Some(whole) = self.whole else { return true };
        Fresh::new(Kind::Speakers)
            .and_then(|now| now.device())
            .is_ok_and(|now| (now.channels >= channels) != whole)
    }
}

impl Output {
    /// Opens the output for a last voice with this format. May take a while, so never with the turn.
    pub fn open(
        to: Option<AudioOutput>,
        channels: usize,
        rate: u32,
        stats: Arc<Stats>,
        min_pull: u32,
    ) -> HostResult<Self> {
        let expected = |reported: u32| reported.max(min_pull);
        let pull = expected(SILENT_PULL);
        let ring = |pull| {
            Arc::new(Ring::new(
                channels,
                rate,
                prefill(rate, pull),
                stats.clone(),
            ))
        };
        Ok(match to {
            None => Self {
                ring: ring(pull),
                player: Player::Offline,
                pull,
            },
            Some(AudioOutput::Silent) => {
                let ring = ring(pull);
                let player = Player::Silent {
                    _device: Silent::start(ring.clone())?,
                };
                Self { ring, player, pull }
            }
            Some(AudioOutput::Speakers) => {
                let fresh = Fresh::new(Kind::Speakers)?;
                let device = fresh.device()?;
                let pull = expected(device.pull);
                let ring = ring(pull);
                // Every channel if the device has them all; otherwise the ring folds them to stereo.
                let whole = device.channels >= channels && channels > 2;
                let unit = fresh.connect(ring.clone(), if whole { channels } else { 2 })?;
                Self {
                    ring,
                    player: Player::Speakers { unit, whole },
                    pull,
                }
            }
        })
    }

    /// Snapshot only atomics under the engine lock. The actual device query can block.
    pub fn probe(&self) -> Option<Probe> {
        let Player::Speakers { unit, whole } = &self.player else {
            return None;
        };
        let min_pull = self.min_pull();
        if min_pull > self.pull {
            return Some(Probe {
                min_pull,
                whole: None,
            });
        }
        (unit.take_device_changed() && self.ring.channels() > 2).then_some(Probe {
            min_pull,
            whole: Some(*whole),
        })
    }

    fn min_pull(&self) -> u32 {
        self.ring.largest_pull().max(self.pull)
    }

    /// The device could not be opened again: this one stays.
    pub fn keep(&mut self) {
        self.pull = self.min_pull();
    }
}

/// The device of a muted run.
struct Silent {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Silent {
    fn start(ring: Arc<Ring>) -> HostResult<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("silent sound output".into())
            .spawn(move || {
                clock::wake_me_on_time();
                // Two channels, as almost every device, so that folding is part of a muted run too.
                let mut thrown_away = vec![0.0f32; 2 * SILENT_PULL as usize];
                let start = clock::now();
                for n in 0u64.. {
                    let ns = u128::from(n) * u128::from(SILENT_PULL) * 1_000_000_000;
                    let due = start + (ns / u128::from(ring.rate())) as u64;
                    while let Some(rest) = clock::until(due) {
                        std::thread::sleep(rest);
                    }
                    if stopped.load(Acquire) {
                        return;
                    }
                    ring.render_output(&mut thrown_away, 2, due);
                    std::hint::black_box(&thrown_away);
                }
            })
            .map_err(|e| format!("no thread for the silent sound output: {e}"))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Silent {
    fn drop(&mut self) {
        self.stop.store(true, Release);
        if let Some(thread) = self.thread.take() {
            // It ends within one callback, 11 ms. A panic there has already ended the program.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[test]
fn larger_callback_converges_on_first_reopen() {
    let open = |min| Output::open(None, 2, 48000, Arc::default(), min).unwrap();
    let old = open(0);
    let mut samples = [0.; 4096];
    old.ring.render(&mut samples, 2, 0);
    assert!(old.min_pull() > old.pull);
    let next = open(old.min_pull());
    next.ring.render(&mut samples, 2, 0);
    assert_eq!(next.pull, 2048);
    assert_eq!(next.min_pull(), next.pull);
    assert!(next.ring.push(&[1.; 4096]));
    next.ring.render(&mut samples, 2, 0);
    assert_eq!(next.ring.waiting(), 2048);
}
