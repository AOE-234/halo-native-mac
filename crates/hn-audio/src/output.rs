//! Where the mixed sound goes.
//!
//! * [`AudioOutput::Speakers`]: the Mac's output device, or the one that [`crate::device`] says.
//! * [`AudioOutput::Silent`] (`--mute`): a thread of ours that calls the ring exactly as a device would, 512 frames at a
//!   time at 48 kHz, and throws the samples away. No device is opened. Everything before that point is the same.
//! * Offline: nobody calls, and the caller of [`crate::Offline`] takes the passes itself.
use crate::{
    clock,
    coreaudio::{Fresh, Kind, Unit, on_speakers},
    device,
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

/// An output that has not asked for sound for this long is given up. Also the time between two tries to open another.
pub(crate) const LOST: u64 = 3_000_000_000;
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
    health: Health,
}

/// When an output is given up.
struct Health {
    opened: u64,
    /// It has this long until it wants sound for the first time.
    begins: u64,
    /// After a try that failed: not before this.
    again: u64,
}
impl Health {
    fn new(now: u64, begins: u64) -> Self {
        Self {
            opened: now,
            begins,
            again: 0,
        }
    }
    /// `elsewhere`: sound belongs to another device now. `asked`: when this one last wanted sound.
    fn is_over(&self, elsewhere: bool, asked: u64, now: u64) -> bool {
        let silent = is_silent(self.opened, self.begins, asked, now);
        (elsewhere || silent) && now >= self.again
    }
    /// It was opened and has never wanted sound. One that did gets another try first.
    fn never_played(&self, asked: u64, now: u64) -> bool {
        asked <= self.opened && is_silent(self.opened, self.begins, asked, now)
    }
}
/// An output that was opened at `opened` and last wanted sound at `asked` is given up.
pub(crate) fn is_silent(opened: u64, begins: u64, asked: u64, now: u64) -> bool {
    match asked > opened {
        true => now.saturating_sub(asked) > LOST,
        false => now.saturating_sub(opened) > begins,
    }
}

enum Player {
    /// `held`: it stands in for the speakers ([`device::hold`]).
    Silent {
        _device: Silent,
        held: bool,
    },
    Speakers {
        unit: Unit,
        whole: bool,
    },
    Offline,
}

#[derive(Clone, Copy)]
pub(crate) struct Probe {
    pub min_pull: u32,
    // None when a larger pull alone requires reopening.
    whole: Option<bool>,
    /// The app's own choice, if it does not play. 0: nothing to give up.
    refused: u32,
}

impl Probe {
    /// Not under the engine lock.
    pub fn needs_reopen(self, channels: usize) -> bool {
        if self.refused != 0 {
            device::refuse(self.refused);
        }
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
        let held = to == Some(AudioOutput::Speakers) && device::is_held();
        let to = if held { Some(AudioOutput::Silent) } else { to };
        let expected = |reported: u32| reported.max(min_pull);
        let pull = expected(SILENT_PULL);
        let health = Health::new(clock::now(), LOST);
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
                health,
            },
            Some(AudioOutput::Silent) => {
                let ring = ring(pull);
                let player = Player::Silent {
                    _device: Silent::start(ring.clone())?,
                    held,
                };
                Self {
                    ring,
                    player,
                    pull,
                    health,
                }
            }
            Some(AudioOutput::Speakers) => {
                let open = |fresh: Fresh| {
                    let device = fresh.device()?;
                    let pull = expected(device.pull);
                    let ring = ring(pull);
                    // Every channel if the device has them all; otherwise the ring folds them to stereo.
                    let whole = device.channels >= channels && channels > 2;
                    let unit = fresh.connect(ring.clone(), if whole { channels } else { 2 })?;
                    let health = Health::new(clock::now(), device::begins_within(unit.chosen()));
                    Ok(Self {
                        ring,
                        player: Player::Speakers { unit, whole },
                        pull,
                        health,
                    })
                };
                on_speakers(open)?
            }
        })
    }

    /// Snapshot only atomics under the engine lock. The actual device query can block.
    pub fn probe(&self) -> Option<Probe> {
        let Player::Speakers { unit, whole } = &self.player else {
            let held = matches!(self.player, Player::Silent { held: true, .. });
            let now = clock::now();
            return (held && !device::is_held() && now >= self.health.again).then_some(Probe {
                min_pull: 0,
                whole: None,
                refused: 0,
            });
        };
        let min_pull = self.min_pull();
        let (asked, now) = (self.ring.last_asked(), clock::now());
        if min_pull > self.pull || self.health.is_over(unit.is_elsewhere(), asked, now) {
            let refused = self.health.never_played(asked, now);
            return Some(Probe {
                min_pull,
                whole: None,
                refused: if refused { unit.chosen() } else { 0 },
            });
        }
        (unit.take_device_changed() && self.ring.channels() > 2).then_some(Probe {
            min_pull,
            whole: Some(*whole),
            refused: 0,
        })
    }

    fn min_pull(&self) -> u32 {
        self.ring.largest_pull().max(self.pull)
    }

    /// The device could not be opened again: this one stays.
    pub fn keep(&mut self) {
        self.pull = self.min_pull();
        self.health.again = clock::now() + LOST;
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
fn speakers_that_are_held_are_opened_when_they_are_let_go() {
    let open = |to| Output::open(to, 2, 48000, Arc::default(), 0).unwrap();
    device::hold(true);
    let (speakers, muted) = (
        open(Some(AudioOutput::Speakers)),
        open(Some(AudioOutput::Silent)),
    );
    assert!(matches!(speakers.player, Player::Silent { held: true, .. }));
    assert!(speakers.probe().is_none(), "nobody plays yet");
    device::hold(false);
    assert!(speakers.probe().is_some_and(|probe| probe.needs_reopen(2)));
    assert!(muted.probe().is_none(), "a muted match stays muted");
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

#[cfg(test)]
#[test]
fn an_output_that_wants_nothing_or_is_not_the_right_one_is_given_up() {
    const S: u64 = 1_000_000_000;
    let mut health = Health::new(10 * S, LOST);
    // It has just been opened, and asks every few milliseconds from then on.
    assert!(!health.is_over(false, 0, 12 * S));
    assert!(!health.is_over(false, 99 * S, 100 * S));
    // The television was unplugged, or the sound service began anew.
    assert!(health.is_over(false, 99 * S, 103 * S));
    // It gets another try. One that has never wanted anything does not.
    assert!(!health.never_played(99 * S, 103 * S));
    assert!(!health.never_played(0, 12 * S) && health.never_played(0, 14 * S));
    // Bluetooth headphones may take longer to begin, but not longer to go on.
    let pods = Health::new(10 * S, 6 * S);
    assert!(!pods.is_over(false, 0, 15 * S) && !pods.never_played(0, 15 * S));
    assert!(pods.is_over(false, 0, 17 * S) && pods.never_played(0, 17 * S));
    assert!(pods.is_over(false, 12 * S, 16 * S));
    // Headphones were chosen: at once.
    assert!(health.is_over(true, 100 * S, 100 * S));
    // There is no other one yet. The mixer looks a hundred times a second, and must not try each time.
    health.again = 103 * S;
    assert!(!health.is_over(true, 100 * S, 101 * S));
    assert!(health.is_over(true, 100 * S, 103 * S));
}
