//! What a match leaves out of its pictures instead of ending. Off unless the app asks for it.
use super::*;
use hn_abi::services::not_built_ahead;
use hn_metal::archive::Written;
use std::{
    cell::RefCell,
    collections::HashSet,
    time::{Duration, Instant},
};

pub(crate) type Tell = Box<dyn Fn(&str) + Send>;

pub(super) struct LeftOut {
    tell: Tell,
    told: RefCell<HashSet<String>>,
}

impl LeftOut {
    /// Two spellings of the same pipeline are one gap. `draw` is what the game asked for, which is not the same for the
    /// steps of lit smoke.
    pub fn pipeline(&self, desc: &PipelineDesc, draw: &PipelineDesc) {
        // What its pixel shader writes is not asked: at worst a gap is written down twice.
        let one = Written::default().key(hn_shaders::state::canonical(desc));
        let mut words = not_built_ahead(desc);
        if desc != draw {
            words += &format!(", a step of {draw:?}");
        }
        self.once(not_built_ahead(&one), &words);
    }
    fn once(&self, name: String, words: &str) {
        if self.told.borrow_mut().insert(name) {
            (self.tell)(words);
        }
    }
}

impl Core {
    pub(crate) fn leave_out(&mut self, tell: Tell) {
        self.left_out = Some(LeftOut {
            tell,
            told: RefCell::default(),
        });
    }

    /// For a drawing that cannot be made with what is bound. An error, or `Ok` if it is to be left out.
    pub(super) fn not_drawn(&self, what: String) -> Res<()> {
        let Some(l) = &self.left_out else {
            return Err(what);
        };
        self.misses();
        let named = |stage: usize| match &self.state.stages[stage].shader {
            Some(o) => o.what.shader().map(|s| s.id.to_string()),
            None => Ok("none".into()),
        };
        let words = format!("{what} (vs {}, ps {})", named(VS)?, named(PS)?);
        l.once(words.clone(), &words);
        Ok(())
    }

    /// A drawing with what is bound now is left out.
    pub(super) fn misses(&self) {
        self.targets(|t| t.missed.set(self.reach.picture));
    }
    /// A drawing with what is bound now has been recorded.
    pub(super) fn draws(&mut self) {
        self.targets(|t| t.filled.set(self.reach.picture));
        self.reach.is_noted = true;
    }
    fn targets(&self, note: impl Fn(&Texture)) {
        let s = &self.state;
        let all = s.colors.iter().chain(&s.pixel_writable);
        all.filter_map(written).for_each(note);
    }
    /// The same for a compute step.
    pub(super) fn works_out(&self) {
        let all = self.state.writable.iter().filter_map(written);
        all.for_each(|t| t.filled.set(self.reach.picture));
    }
    /// A copy of a picture that lacks everything lacks everything too.
    pub(super) fn copied(&self, to: &Texture, from: &Texture) {
        let now = self.reach.picture;
        let empty = from.missed.get() == now && from.filled.get() != now;
        if empty { &to.missed } else { &to.filled }.set(now);
    }
    /// At every finished picture: have the players seen nothing for a while because something was left out?
    pub(crate) fn is_blind(&mut self, shown: &Texture) -> bool {
        let r = &mut self.reach;
        let [reached, missed] = [&shown.filled, &shown.missed].map(|n| n.get() == r.picture);
        r.picture += 1;
        r.is_noted = false;
        r.is_blind(Instant::now(), reached, missed)
    }

    /// The same for something of another kind in a shader's table. A compute step is never left out.
    pub(super) fn wrong_kind(&self, stage: usize, what: String) -> Res<Option<u64>> {
        if stage == CS {
            return Err(what);
        }
        self.not_drawn(what).map(|()| None)
    }
}

/// The texture that is written to through this view.
fn written(view: &Slotted) -> Option<&Texture> {
    let view = view.as_ref()?.what.view().ok()?;
    view.of.what.texture_root().ok()
}

/// Nothing has reached the picture that is shown for so long, and something that should have was left out.
const BLIND: Duration = Duration::from_secs(3);
/// So much of the time between two pictures counts at most: the game may have stood still.
const TURN: Duration = Duration::from_millis(100);

/// Whether the players see anything of what the game draws. Each texture knows the last picture for which something was
/// drawn or copied into it, and the last for which something was left out.
pub(super) struct Reach {
    /// The number of the picture that is being drawn. No texture begins with it.
    picture: u64,
    /// The targets of the pass that is open know that something was drawn.
    pub is_noted: bool,
    /// For how long the game has played, if each picture since then lacked something and nothing reached any of them.
    since: Option<Duration>,
    last: Option<Instant>,
}
impl Default for Reach {
    fn default() -> Self {
        Self {
            picture: 1,
            is_noted: false,
            since: None,
            last: None,
        }
    }
}

impl Reach {
    /// A picture is finished. Are the players without one?
    fn is_blind(&mut self, now: Instant, reached: bool, missed: bool) -> bool {
        let turn = self.last.replace(now).map_or(TURN, |last| now - last);
        self.since = match self.since {
            // Dark or still by itself, as while it loads or fades: nothing that should have been seen was left out.
            _ if reached || !missed => None,
            Some(since) => Some(since + turn.min(TURN)),
            None => Some(Duration::ZERO),
        };
        self.since.is_some_and(|since| since >= BLIND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After how many seconds of these pictures, `(seconds, reached, missed)` each, the players are asked.
    fn asked(pictures: impl Iterator<Item = (f64, bool, bool)>) -> Option<f64> {
        let (mut r, start) = (Reach::default(), Instant::now());
        pictures
            .into_iter()
            .find(|&(at, reached, missed)| {
                r.is_blind(start + Duration::from_secs_f64(at), reached, missed)
            })
            .map(|(at, ..)| at)
    }

    #[test]
    fn only_a_picture_that_stays_away_for_three_seconds_asks_the_players() {
        let turns = || (0..1200).map(|n| f64::from(n) / 120.);
        let after =
            |at: Option<f64>, wanted: f64| assert!((at.unwrap() - wanted).abs() < 0.1, "{at:?}");
        after(asked(turns().map(|at| (at, false, true))), 3.);
        // It was left out until the game went dark by itself, as for a film.
        assert_eq!(asked(turns().map(|at| (at, false, at < 2.9))), None);
        // The game draws nothing, as while it loads: that is no gap.
        assert_eq!(asked(turns().map(|at| (at, false, false))), None);
        // Only a part is missing, or the picture comes back in time.
        assert_eq!(asked(turns().map(|at| (at, true, true))), None);
        assert_eq!(asked(turns().map(|at| (at, at % 2.9 < 0.01, true))), None);
        // The players' menu was open for a minute. The game stood still, so that does not count.
        let stood = turns().map(|at| (if at < 1. { at } else { at + 60. }, false, true));
        after(asked(stood), 63.);
    }
}
