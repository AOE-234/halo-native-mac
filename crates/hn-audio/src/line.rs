//! Sound that a game mixes by itself and hands over in pieces: Halo CE's FMOD through WASAPI, Halo 2's Miles through
//! `waveOut`. One [`Ring`] and one output for as long as the match lasts, however often the game opens its device.
//!
//! Both games take the amount that waits for their only clock. So with an output that amount follows the output exactly.
//! Without one ([`AudioOutput::Silent`], or a Mac that has none just now) the time takes the sound out, or the game's
//! mixer would stand still and with it everything that waits for a sound to end.
//!
//! Core Audio's callback only sees the ring. The lock here is between game threads, which hold the turn, and nobody waits
//! while holding it.
use crate::{
    clock,
    coreaudio::{Fresh, Unit, on_speakers},
    device,
    output::{LOST, is_silent},
    report::{Stats, lock},
    ring::Ring,
};
use hn_abi::{
    HostResult, TurnScheduler,
    services::{AudioOutput, blocking},
};
use std::{
    io::Write,
    sync::{Arc, Mutex},
};

/// Every output is asked for two channels; Core Audio spreads them.
const CHANNELS: usize = 2;

pub struct Line {
    ring: Arc<Ring>,
    output: AudioOutput,
    turns: &'static dyn TurnScheduler,
    state: Mutex<State>,
}
struct State {
    unit: Option<Unit>,
    /// Somebody is opening one, without the turn.
    opening: bool,
    /// When the last try to open one ended.
    tried: u64,
    /// So long after that it may want sound for the first time. Without one: the next try.
    begins: u64,
    /// The speakers are not to be opened yet ([`device::hold`]).
    held: bool,
    /// The log has said that there is none.
    told: bool,
    /// The time that takes the sound out while there is no unit: since `start`, `taken` frames were due.
    start: u64,
    taken: u64,
}

fn connect(ring: &Arc<Ring>) -> HostResult<Unit> {
    on_speakers(|fresh: Fresh| {
        fresh.device()?;
        fresh.connect(ring.clone(), CHANNELS)
    })
}

impl Line {
    /// Never fails: without a device now, there may be one later. Call with the turn, which is given up meanwhile.
    pub fn open(
        turns: &'static dyn TurnScheduler,
        output: AudioOutput,
        rate: u32,
        channels: usize,
        stats: Arc<Stats>,
        now: u64,
    ) -> Self {
        let held = output == AudioOutput::Speakers && device::is_held();
        let line = Self {
            // How much waits is the game's own choice. Miles never offers a piece again that found no room, and with a
            // slow device it wants up to half a second.
            ring: Arc::new(Ring::with_room(channels, rate, 1, rate.into(), stats)),
            output,
            turns,
            state: Mutex::new(State {
                unit: None,
                opening: output == AudioOutput::Speakers && !held,
                held,
                tried: now,
                begins: LOST,
                told: false,
                start: now,
                taken: 0,
            }),
        };
        if output == AudioOutput::Speakers && !held {
            line.open_output(None, 0);
        }
        line
    }

    /// What the output reads from.
    pub fn ring(&self) -> &Ring {
        &self.ring
    }
    /// Frames that wait, after all that was played up to `now`. Call with the turn.
    pub fn waiting(&self, now: u64) -> u64 {
        self.settle(now);
        self.ring.waiting()
    }
    /// Frames handed over so far, and how many of them are over: played, or cleared away.
    pub fn progress(&self, now: u64) -> (u64, u64) {
        let waiting = self.waiting(now);
        let written = self.ring.written();
        (written, written - waiting)
    }
    /// False, with nothing written, if there is no room. Only one thread at a time.
    pub fn write(&self, frames: &[f32], now: u64) -> bool {
        // What was due before these frames came must not be taken out of them.
        self.settle(now);
        self.ring.push(frames)
    }
    /// Nothing that waits now is played any more. The output goes on.
    pub fn clear(&self) {
        self.ring.clear();
    }
    /// Whether sound is meant to be coming: no gap is counted otherwise.
    pub fn set_fed(&self, fed: bool) {
        self.ring.set_fed(fed);
    }

    fn settle(&self, now: u64) {
        let old = {
            let mut state = lock(&self.state);
            if state.unit.is_none() {
                state.play_by_time(&self.ring, now);
            }
            let asked = state.unit.as_ref().map_or(0, |_| self.ring.last_asked());
            let elsewhere = state.unit.as_ref().is_some_and(Unit::is_elsewhere);
            let let_go = state.held && !device::is_held();
            let lost = self.output == AudioOutput::Speakers
                && !state.opening
                && (let_go
                    || !state.held
                        && (elsewhere || is_silent(state.tried, state.begins, asked, now)));
            if !lost {
                return;
            }
            (state.opening, state.held) = (true, false);
            // It was opened and has never wanted sound.
            let refused = !elsewhere && asked <= state.tried;
            let old = state.unit.take();
            let chosen = old.as_ref().map_or(0, Unit::chosen);
            (old, if refused { chosen } else { 0 })
        };
        self.open_output(old.0, old.1);
    }

    /// `opening` is set, so nobody else is here. The old unit has to be gone first: a ring has one reader.
    /// `refused`: the app's own choice, if it does not play.
    fn open_output(&self, old: Option<Unit>, refused: u32) {
        let unit = blocking(self.turns, || {
            drop(old);
            if refused != 0 {
                device::refuse(refused);
            }
            let unit = connect(&self.ring)?;
            let begins = device::begins_within(unit.chosen());
            HostResult::Ok((unit, begins))
        });
        let now = clock::now();
        let mut state = lock(&self.state);
        // What was due while it opened is not made up for.
        (state.start, state.taken) = (now, 0);
        state.tried = now;
        state.opening = false;
        state.begins = unit.as_ref().map_or(LOST, |(_, begins)| *begins);
        match unit {
            Ok((unit, _)) => (state.unit, state.told) = (Some(unit), false),
            Err(why) if !std::mem::replace(&mut state.told, true) => {
                // Not `eprintln!`: a full disk under the log must not end the match.
                let _ = writeln!(
                    std::io::stderr(),
                    "no sound output now, tried again every 3 seconds: {why}"
                );
            }
            Err(_) => {}
        }
    }
}

impl State {
    /// As a device would, but only when somebody asks how much is left.
    fn play_by_time(&mut self, ring: &Ring, now: u64) {
        if self.opening {
            // The unit that is being opened may be reading already.
            return;
        }
        let ns = u128::from(now.saturating_sub(self.start));
        let due = (ns * u128::from(ring.rate()) / 1_000_000_000) as u64;
        // One too many when there are not enough, so that the ring sees the gap a device would have had.
        let mut frames = due.saturating_sub(self.taken).min(ring.waiting() + 1);
        self.taken = self.taken.max(due);
        let mut thrown_away = [0.0f32; 512 * CHANNELS];
        while frames > 0 {
            let n = frames.min(512);
            ring.render(&mut thrown_away[..n as usize * CHANNELS], CHANNELS, now);
            frames -= n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;
    fn muted(rate: u32) -> Line {
        // Never used: a muted line does not give the turn up.
        let turns = Box::leak(Box::<crate::world::Turns>::default());
        Line::open(turns, AudioOutput::Silent, rate, 2, Arc::default(), 5)
    }

    #[test]
    fn time_plays_a_muted_line_at_its_own_rate() {
        for rate in [44_100, 48_000] {
            let line = muted(rate);
            let mut written = 0;
            // Ten seconds, looked at every 7 ms, always filled up to 1,920 frames.
            for n in 0..=10_000 / 7 {
                let now = 5 + 7 * MS * n;
                let room = 1920 - line.waiting(now);
                assert!(line.write(&vec![0.5; 2 * room as usize], now));
                written += room;
            }
            let expected = u64::from(rate) * 9_996 / 1000 + 1920;
            assert!(written.abs_diff(expected) <= 1, "{written} at {rate}");
            assert_eq!(line.progress(5 + 9_996 * MS).0, written);
        }
    }

    #[test]
    fn time_before_the_sound_came_is_not_taken_out_of_it() {
        let line = muted(48_000);
        assert_eq!(line.waiting(5 + 500 * MS), 0);
        assert!(line.write(&[0.5; 960], 5 + 900 * MS));
        assert_eq!(line.waiting(5 + 900 * MS), 480);
        assert_eq!(line.waiting(5 + 905 * MS), 240);
        line.clear();
        assert_eq!(line.progress(5 + 905 * MS), (480, 480));
        assert!(line.write(&[0.5; 960], 5 + 906 * MS));
        assert_eq!(line.waiting(5 + 911 * MS), 240);
    }
}
