//! Which game step it is, for the input script and for the pictures. The engine does not tell; its own clock is read
//! whenever it asks for a controller or finishes a picture.
use crate::{games::Steps, live::Seats};
use hn_abi::{InputHost, hooks::hn_thread_block, services::PadState};
use hn_input::{Input, Playback, Script};
use std::{
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

static INDEX: AtomicU32 = AtomicU32::new(u32::MAX);
/// How the loaded engine's count is read. Empty for the two whose count nobody has found.
static READER: OnceLock<unsafe fn(*const u8) -> Option<u32>> = OnceLock::new();
static FINISHED: AtomicU32 = AtomicU32::new(0);

/// The number the engine finds its data for a thread by, and how its count is read. Once it is loaded.
pub fn set_engine(index: u32, how: Steps) {
    if let Steps::Engine(reader) = how {
        READER.get_or_init(|| reader);
    }
    INDEX.store(index, Relaxed);
}

/// For [`Steps::Clock`]: this much play so far.
pub fn set_played(time: Duration) {
    FINISHED.store((time.as_millis() * 60 / 1000) as u32, Relaxed);
}

/// Steps finished so far, as last seen.
pub fn finished() -> u32 {
    FINISHED.load(Relaxed)
}

/// Reads the engine's clock if this thread has one. For game threads that hold the turn.
pub fn look() -> u32 {
    let index = INDEX.load(Relaxed);
    if let (true, Some(reader)) = (index != u32::MAX, READER.get()) {
        // SAFETY: a game thread with the turn, and the engine's own index and reader.
        let now = unsafe { reader(hn_thread_block(index)) };
        if let Some(now) = now {
            FINISHED.store(now, Relaxed);
        }
    }
    finished()
}

/// The controllers of the match: live ones, or a script that follows the game's steps.
pub struct Pads {
    input: Arc<Input>,
    script: Option<Mutex<(Playback, u32)>>,
    /// Who holds what, when the menu decided.
    seats: Option<Seats>,
}

impl Pads {
    pub fn new(
        input: Arc<Input>,
        script: Option<Script>,
        players: u32,
        seats: Option<Seats>,
    ) -> Self {
        let script = script.map(|script| {
            let playback = Playback::new(input.clone(), script, players as usize);
            Mutex::new((playback, 0))
        });
        Self {
            input,
            script,
            seats,
        }
    }

    /// The menu closes: what is still held down does not count.
    pub fn hand_over(&self) {
        if let Some(seats) = &self.seats {
            seats.hand_over(&self.input);
        }
    }
}

impl InputHost for Pads {
    fn pad(&self, player: usize) -> Option<PadState> {
        let now = look();
        if let Some(script) = &self.script {
            let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
            // While it loads, the engine's clock may start again.
            if now > script.1 {
                script.0.set_tick(now);
                script.1 = now;
            }
        }
        match &self.seats {
            Some(seats) if self.script.is_none() => seats.pad(&self.input, player),
            _ => self.input.pad(player),
        }
    }
    fn rumble(&self, player: usize, low: u16, high: u16) {
        match &self.seats {
            Some(seats) => {
                if let Some(place) = seats.place(player).filter(|_| seats.shakes(player)) {
                    self.input.rumble(place, low, high);
                }
            }
            None => self.input.rumble(player, low, high),
        }
    }
}
