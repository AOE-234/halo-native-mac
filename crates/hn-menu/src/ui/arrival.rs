//! How the lobby's window comes back after a match. The match's window lies over it, and a window of an app that is not in
//! front lies below those of the others: whatever is open on the Mac would be seen as soon as the match's goes. So the
//! window is laid on top of all of them first, and only the turn after that asks for the front. It stays on top until the
//! match's window has gone.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Ask macOS for the front. The window lies on top already.
    TakeTheFront,
    /// An ordinary window again, which others may cover.
    Settle,
}

#[derive(Debug, Default)]
pub(super) enum Arrival {
    #[default]
    No,
    /// It was laid on top this moment.
    OnTop,
    /// It asked for the front then.
    Asked(f64),
}
/// So long after the lobby has the front. The match's window goes well within that.
const STAYS: f64 = 1.;
/// If macOS gives it the front only later, or never, it does not lie over the others for longer.
const LONGEST: f64 = 3.;

impl Arrival {
    /// The window has just been laid on top.
    pub fn begin(&mut self) {
        *self = Self::OnTop
    }
    /// Another match has the screen, or the window came in the ordinary way.
    pub fn end(&mut self) {
        *self = Self::No
    }
    /// For every turn, after macOS has been given its own.
    pub fn look(&mut self, in_front: bool, now: f64) -> Option<Step> {
        match *self {
            Self::No => None,
            Self::OnTop => {
                *self = Self::Asked(now);
                Some(Step::TakeTheFront)
            }
            Self::Asked(since) => {
                let over = now - since >= if in_front { STAYS } else { LONGEST };
                over.then(|| {
                    *self = Self::No;
                    Step::Settle
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What it does in ten seconds, and when. macOS gives it the front after `granted` seconds.
    fn steps(granted: f64) -> Vec<(Step, f64)> {
        let mut arrival = Arrival::default();
        assert_eq!(arrival.look(true, 0.), None, "nothing has come back");
        arrival.begin();
        let turns = (0..1000).map(|n| f64::from(n) / 100.);
        turns
            .filter_map(|now| Some((arrival.look(now >= granted, now)?, now)))
            .collect()
    }

    /// Another app's window could be read for a fifth of a second at every "Return to lobby".
    #[test]
    fn the_lobby_lies_on_top_until_the_match_has_gone() {
        // The usual case, a slow one, and a macOS that refuses.
        for (granted, settles) in [(0.05, 1.), (1.5, 1.5), (99., 3.)] {
            let all = steps(granted);
            let kinds: Vec<_> = all.iter().map(|(step, _)| *step).collect();
            assert_eq!(kinds, [Step::TakeTheFront, Step::Settle]);
            assert!((all[1].1 - settles).abs() < 0.02, "{granted}: {all:?}");
        }
        let mut arrival = Arrival::default();
        arrival.begin();
        arrival.end();
        assert_eq!(arrival.look(false, 0.), None, "the next match has begun");
    }
}
