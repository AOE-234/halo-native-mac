//! Made-up sound and made-up answers. Nothing here opens a microphone, asks macOS or makes a sound.
mod session;
mod small;
mod voice;

use crate::{
    Why,
    session::{Allowed, Hearing, Mac, Question},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

/// What a made-up Mac is told, and what it was asked to do.
pub(crate) struct Made {
    pub microphone: bool,
    pub allowed: [Allowed; 2],
    pub opens: Result<(), Why>,
    /// How loud the next 20 ms are. `None`: no sound at all comes.
    pub loud: Option<f32>,
    pub hearings: VecDeque<Hearing>,
    pub hints: Vec<String>,
    /// asked, opened, ended, closed while it was open
    pub asked: Vec<Question>,
    pub opened: u32,
    pub ended: u32,
    pub is_open: bool,
    seed: u32,
}
#[derive(Clone)]
pub(crate) struct Fake(Arc<Mutex<Made>>);
impl Fake {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Made {
            microphone: true,
            allowed: [Allowed::Yes; 2],
            opens: Ok(()),
            loud: Some(0.0008),
            hearings: VecDeque::new(),
            hints: Vec::new(),
            asked: Vec::new(),
            opened: 0,
            ended: 0,
            is_open: false,
            seed: 1,
        })))
    }
    pub fn set(&self) -> MutexGuard<'_, Made> {
        self.0.lock().unwrap()
    }
}
pub(crate) fn all(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}
impl Mac for Fake {
    fn has_microphone(&mut self) -> bool {
        self.set().microphone
    }
    fn allowed(&mut self, question: Question) -> Allowed {
        self.set().allowed[question as usize]
    }
    fn ask(&mut self, question: Question) {
        let mut m = self.set();
        m.asked.push(question);
        m.allowed[question as usize] = Allowed::Waiting;
    }
    fn open(&mut self, hints: &[String]) -> Result<(), Why> {
        let mut m = self.set();
        assert_eq!(m.allowed, [Allowed::Yes; 2], "opened without a yes");
        m.hints = hints.to_vec();
        m.opened += 1;
        m.is_open = m.opens.is_ok();
        m.opens
    }
    fn sound(&mut self, into: &mut Vec<f32>) -> f64 {
        let mut m = self.set();
        if let Some(loud) = m.loud.filter(|_| m.is_open) {
            for _ in 0..960 {
                // Noise, the same every time.
                m.seed = m.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (m.seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
                into.push(noise * loud * 1.732);
            }
        }
        48_000.0
    }
    fn heard(&mut self) -> Option<Hearing> {
        self.set().hearings.pop_front()
    }
    fn end(&mut self) {
        let mut m = self.set();
        m.ended += 1;
        m.is_open = false;
    }
    fn close(&mut self) {
        self.set().is_open = false;
    }
}
