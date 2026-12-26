//! The newest state of each player, for any number of readers. The game reads it while it holds the turn, so a reader
//! never takes a lock and a writer that is interrupted halfway does not hold one up.
use crate::PLAYERS;
use hn_abi::services::PadState;
use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicU32, AtomicU64, Ordering::*, fence},
};

const SLOTS: u32 = 8;
const PRESENT: u64 = 1 << 32;

/// The last eight states. `newest` counts changes: XInput's packet number, and the place of the newest state.
#[derive(Default)]
struct Player {
    newest: AtomicU32,
    slots: [[AtomicU64; 2]; SLOTS as usize],
    writer: Mutex<()>,
}

fn pack(pad: Option<PadState>) -> [u64; 2] {
    let Some(p) = pad else { return [0, 0] };
    let half = |v: i16| u64::from(v as u16);
    [
        PRESENT
            | u64::from(p.buttons)
            | u64::from(p.left_trigger) << 16
            | u64::from(p.right_trigger) << 24,
        half(p.left_x) | half(p.left_y) << 16 | half(p.right_x) << 32 | half(p.right_y) << 48,
    ]
}

fn unpack([a, b]: [u64; 2]) -> Option<PadState> {
    (a & PRESENT != 0).then_some(PadState {
        buttons: a as u16,
        left_trigger: (a >> 16) as u8,
        right_trigger: (a >> 24) as u8,
        left_x: b as i16,
        left_y: (b >> 16) as i16,
        right_x: (b >> 32) as i16,
        right_y: (b >> 48) as i16,
    })
}

impl Player {
    fn slot(&self, n: u32) -> &[AtomicU64; 2] {
        &self.slots[(n % SLOTS) as usize]
    }
    fn read(&self) -> (u32, [u64; 2]) {
        loop {
            let n = self.newest.load(Acquire);
            let words = self.slot(n).each_ref().map(|w| w.load(Relaxed));
            fence(Acquire);
            // A writer reuses this place only after seven newer states. Then, and only then, look again.
            if self.newest.load(Relaxed).wrapping_sub(n) < SLOTS - 1 {
                return (n, words);
            }
        }
    }
    fn write(&self, words: [u64; 2]) {
        let _one_at_a_time = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let (n, old) = self.read();
        if old == words {
            return;
        }
        // Pairs with the fence in `read`: whoever sees these words also sees that `newest` had come this far.
        fence(Release);
        let next = n.wrapping_add(1);
        for (place, word) in self.slot(next).iter().zip(words) {
            place.store(word, Relaxed);
        }
        self.newest.store(next, Release);
    }
}

#[derive(Default)]
pub(crate) struct Board([Player; PLAYERS]);
impl Board {
    /// The packet number and the state. The number changes exactly when the state does.
    pub fn read(&self, player: usize) -> Option<(u32, PadState)> {
        let (n, words) = self.0.get(player)?.read();
        unpack(words).map(|pad| (n, pad))
    }
    pub fn write(&self, player: usize, pad: Option<PadState>) {
        self.0[player].write(pack(pad));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn every_field_survives_and_the_number_counts_changes() {
        let board = Board::default();
        assert_eq!(board.read(0), None);
        assert_eq!(board.read(4), None);
        let pad = PadState {
            buttons: 0x8001,
            left_trigger: 1,
            right_trigger: 255,
            left_x: -32768,
            left_y: 32767,
            right_x: -1,
            right_y: 2,
        };
        board.write(0, Some(pad));
        board.write(0, Some(pad));
        assert_eq!(board.read(0), Some((1, pad)));
        board.write(0, None);
        assert_eq!(board.read(0), None);
        board.write(0, Some(PadState::default()));
        assert_eq!(board.read(0), Some((3, PadState::default())));
    }

    #[test]
    fn a_reader_never_sees_half_of_two_states() {
        let (board, done) = (Board::default(), AtomicBool::new(false));
        let state = |i: u32| PadState {
            buttons: i as u16,
            left_x: i as i16,
            left_y: i as i16,
            right_x: i as i16,
            right_y: i as i16,
            ..PadState::default()
        };
        board.write(0, Some(state(0)));
        std::thread::scope(|s| {
            s.spawn(|| {
                (1..400_000).for_each(|i| board.write(0, Some(state(i))));
                done.store(true, Release);
            });
            for _ in 0..3 {
                s.spawn(|| {
                    let mut last = 0;
                    while !done.load(Acquire) {
                        let (n, p) = board.read(0).unwrap();
                        assert_eq!(p, state(n - 1), "packet {n}");
                        assert!(n >= last);
                        last = n;
                    }
                });
            }
        });
        assert_eq!(board.read(0), Some((400_000, state(399_999))));
    }
}
