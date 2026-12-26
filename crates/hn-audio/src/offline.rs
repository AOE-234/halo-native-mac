//! An engine whose passes somebody takes one by one: no thread, no clock, no device. For checks and recordings.
use crate::{
    engine::{Engine, Mixer},
    ring::Ring,
};
use hn_abi::{GuestCtx, HostResult};
use std::sync::Arc;

pub struct Offline {
    engine: Arc<Engine>,
    mixer: Mixer,
}

impl Offline {
    pub(crate) fn new(engine: Arc<Engine>) -> HostResult<Self> {
        Ok(Self {
            engine,
            mixer: Mixer::default(),
        })
    }

    /// The game address of the `IXAudio2`.
    pub fn address(&self) -> u64 {
        self.engine.address()
    }

    /// Mixes the next 10 ms: the samples of the last voice, all channels of a frame together. `None` if there is no last
    /// voice or the engine is stopped. The samples are also in the ring, if there is room.
    ///
    /// # Safety
    /// `ctx` is this thread's, and the thread holds the turn.
    pub unsafe fn pass(&mut self, ctx: *mut GuestCtx) -> Option<&[f32]> {
        // SAFETY: the caller's promise; `&mut self` keeps others out.
        unsafe { self.engine.pass(ctx, &mut self.mixer) }.then_some(&self.mixer.out[..])
    }

    /// Where a device would take the sound from.
    pub fn ring(&self) -> Option<Arc<Ring>> {
        self.engine.state().output.as_ref().map(|o| o.ring.clone())
    }

    /// References to the engine besides this one: 0 once the game has let it go.
    pub fn others(&self) -> usize {
        Arc::strong_count(&self.engine) - 1
    }
}
