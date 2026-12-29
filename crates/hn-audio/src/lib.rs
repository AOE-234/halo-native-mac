//! XAudio2 on Core Audio (plan P2.5 and P5.1).
//!
//! The game sees the `XAudio2_9Redist.dll` it asks for: four functions by number, and objects in game memory whose method
//! tables hold host-function addresses. Behind them is one mixer.
//!
//! ```text
//! game threads, holding the turn       mixer: a game thread, holding the turn         no turn
//! Start, SubmitSourceBuffer, ...  ->   every 10 ms: voices, the game's own       ->   ring -> Core Audio's callback
//!                                      effects, submixes, callbacks into the game          or the silent output
//! ```
//!
//! * The mixer reads game memory and calls game code (buffer callbacks, and the game's effect objects, which call the
//!   converted Waves files), so it is an ordinary game thread and holds the turn for a whole pass. It gives the turn up
//!   between passes. [`XAudioHost::take_turn_report`] says what that costs.
//! * [`AudioOutput::Silent`] (`--mute`) differs only behind the ring: see [`output`].
//! * **The hook for the Waves files** is XAudio2's own: the game puts an effect object of its own in a voice's effect
//!   chain, and its `Process` calls `WavesFX_Process` through a pointer from `GetProcAddress`. [`effects`] makes that call
//!   and times it.
//! * What XAudio2 can do and this cannot stops by name: xWMA and XMA sound, passes of 1024 frames, the volume meter and
//!   `CreateFX`, more than 8 channels.
//!
//! Not known, so decided here: rates change along straight lines, and levels change over one pass. The reverb is our own
//! ([`reverb`]).
pub mod clock;
mod com;
pub mod coreaudio;
pub mod device;
pub mod dsp;
pub mod effects;
mod engine;
mod guest;
pub mod line;
mod offline;
pub mod output;
pub mod pacer;
pub mod report;
pub mod reverb;
pub mod ring;
pub mod source;
pub mod x3d;

pub use com::{XAUDIO2_9REDIST, hresult};
pub use offline::Offline;
pub use report::{Spread, TurnReport};
pub use ring::{set_user_volume, user_volume};

use engine::Engine;
use hn_abi::{AudioHost, HostResult, ImageLoader, TurnScheduler, Win32Host, services::AudioOutput};
use report::Stats;
use std::{
    sync::{Arc, OnceLock, atomic::Ordering::Relaxed},
    time::Duration,
};

/// The other parts of the app that sound needs.
#[derive(Clone, Copy)]
pub struct AudioServices {
    pub turns: &'static dyn TurnScheduler,
    pub images: &'static dyn ImageLoader,
    pub windows: &'static dyn Win32Host,
}

/// What `--mute` on the command line means.
pub fn output_from_args<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> AudioOutput {
    if args.into_iter().any(|a| a.as_ref() == "--mute") {
        AudioOutput::Silent
    } else {
        AudioOutput::Speakers
    }
}

pub struct XAudioHost {
    services: AudioServices,
    stats: Arc<Stats>,
}

/// What `XAudio2Create` uses when the game calls it.
static INSTALLED: OnceLock<(XAudioHost, AudioOutput)> = OnceLock::new();

impl XAudioHost {
    pub fn new(services: AudioServices) -> Self {
        Self {
            services,
            stats: Arc::default(),
        }
    }

    /// Makes this the sound of the game. Call once, before any game code runs. An error if there is one already.
    pub fn install(mut self, output: AudioOutput) -> HostResult<&'static Self> {
        self.stats = report::way("XAudio2");
        if INSTALLED.set((self, output)).is_err() {
            return Err("the game already has its sound".to_string().into());
        }
        Ok(&INSTALLED.get().expect("set above").0)
    }

    pub(crate) fn installed() -> Option<&'static (Self, AudioOutput)> {
        INSTALLED.get()
    }

    /// The spread of turn time over all passes since the last call.
    pub fn take_turn_report(&self) -> TurnReport {
        self.stats.take_report()
    }

    /// An engine without a mixer thread: whoever has it takes the passes. For checks and recordings. Call with the turn.
    pub fn create_offline(&self) -> HostResult<Offline> {
        let engine = Engine::create(self.services, self.stats.clone(), None)?;
        Ok(Offline::new(engine))
    }
}

impl AudioHost for XAudioHost {
    /// Call with the turn.
    fn create_engine(&self, output: AudioOutput) -> HostResult<u64> {
        let engine = Engine::create(self.services, self.stats.clone(), Some(output))?;
        engine.start_mixer()?;
        Ok(engine.address())
    }
    fn take_mix_time(&self) -> (Duration, Duration) {
        self.stats.take_mix_time()
    }
    fn take_gaps(&self) -> u64 {
        self.stats.gaps.swap(0, Relaxed)
    }
}

// Reuse the integration fixtures to exercise internal voice generations.
#[cfg(test)]
extern crate self as hn_audio;
#[cfg(test)]
#[path = "../tests/world/mod.rs"]
mod world;
