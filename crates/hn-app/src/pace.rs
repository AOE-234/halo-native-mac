//! How fast the game really runs: game steps and pictures against the clock on the wall.
use std::{
    fmt,
    time::{Duration, Instant},
};

/// The first second of a match is still settling, and is left out.
const SETTLING: Duration = Duration::from_secs(1);

/// Looks, 5 to 8 ms apart.
const LOW: u32 = 20;

#[derive(Default)]
pub struct Tally {
    first: Option<Instant>,
    /// Since then: the clock, steps and pictures.
    from: Option<(Instant, u64, u64)>,
    now: Option<(Instant, u64)>,
    steps: u64,
    last: u32,
    /// Looks in a row at which the count was lower.
    low: u32,
    /// The count at the first of them.
    lowest: u32,
}

impl Tally {
    /// Call it often. The engine's count starts again when it goes back to a checkpoint.
    pub fn see(&mut self, step: u32, pictures: u64) {
        // A single low reading is a slip while the engine swaps its data. One that stays is a checkpoint.
        if step >= self.last {
            self.steps += u64::from(step - self.last);
            (self.last, self.low) = (step, 0);
        } else {
            if self.low == 0 {
                self.lowest = step;
            }
            self.low += 1;
            if self.low > LOW {
                self.steps += u64::from(step.saturating_sub(self.lowest));
                (self.last, self.low) = (step, 0);
            }
        }
        let now = Instant::now();
        // Counted from the first step, not from the end of loading.
        if self.steps > 0 && now - *self.first.get_or_insert(now) > SETTLING {
            self.from.get_or_insert((now, self.steps, pictures));
            self.now = Some((now, pictures));
        }
    }
    pub fn steps(&self) -> u64 {
        self.steps
    }
}

impl fmt::Display for Tally {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Some((from, steps, pictures)), Some((now, seen))) = (self.from, self.now) else {
            return write!(f, "too short to tell");
        };
        let seconds = (now - from).as_secs_f64();
        let (steps, pictures) = (self.steps - steps, seen.saturating_sub(pictures));
        write!(
            f,
            "{steps} steps and {pictures} pictures in {seconds:.2} s, {:.2} steps/s, {:.2} pictures/s",
            steps as f64 / seconds,
            pictures as f64 / seconds
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slip_is_not_counted_and_a_checkpoint_is() {
        let mut t = Tally::default();
        for step in [1, 200, 2, 201] {
            t.see(step, 0);
        }
        assert_eq!(t.steps(), 201);
        for step in 5..=5 + LOW {
            t.see(step, 0);
        }
        t.see(45, 0);
        assert_eq!(t.steps(), 201 + 40);
    }
}
