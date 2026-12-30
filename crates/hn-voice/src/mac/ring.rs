//! From Core Audio's thread to ours, without either waiting for the other.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};

/// Eleven seconds at 48,000 a second. It is emptied fifty times a second.
const ROOM: usize = 1 << 19;

pub(crate) struct Ring {
    samples: Box<[AtomicU32]>,
    /// How many were ever put in and taken out.
    put: AtomicUsize,
    taken: AtomicUsize,
    /// Whether anything is wanted. A late call of a microphone that is closed finds this off.
    pub open: AtomicBool,
}
impl Ring {
    pub fn new() -> Self {
        Self {
            samples: (0..ROOM).map(|_| AtomicU32::new(0)).collect(),
            put: AtomicUsize::new(0),
            taken: AtomicUsize::new(0),
            open: AtomicBool::new(false),
        }
    }
    /// From one thread only. Takes no lock and no memory. What has no room is left out.
    pub fn put(&self, sound: impl Iterator<Item = f32>) {
        if !self.open.load(Acquire) {
            return;
        }
        let mut put = self.put.load(Relaxed);
        let end = self.taken.load(Acquire).wrapping_add(ROOM);
        for s in sound {
            if put == end {
                break;
            }
            self.samples[put % ROOM].store(s.to_bits(), Relaxed);
            put = put.wrapping_add(1);
        }
        self.put.store(put, Release);
    }
    /// From one thread only.
    pub fn take(&self, into: &mut Vec<f32>) {
        let put = self.put.load(Acquire);
        let mut taken = self.taken.load(Relaxed);
        while taken != put {
            into.push(f32::from_bits(self.samples[taken % ROOM].load(Relaxed)));
            taken = taken.wrapping_add(1);
        }
        self.taken.store(taken, Release);
    }
    /// While it is closed. From the thread that takes.
    pub fn wipe(&self) {
        self.taken.store(self.put.load(Acquire), Release);
        for s in &self.samples {
            s.store(0, Relaxed);
        }
    }
}
