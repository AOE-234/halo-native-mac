//! Every state, without a microphone: for tests of the keyboard, and for pictures and films of it.
use crate::{Listen, State, Why};

/// Plays a list of states, each for some seconds, from the first `look` after a `start`. Two that are alike in everything
/// are alike in every picture.
///
/// * a film of a name: [`Played::says`]
/// * the first time ever: `Played::says(&["Ali"]).asked_first()`
/// * refused, no microphone, nothing said: [`Played::ends`]
/// * one picture of one state: [`Played::still`]; all of them: [`Played::every_state`]
#[derive(Clone, Debug)]
pub struct Played {
    list: Vec<(f64, State)>,
    /// Which one, and since when.
    at: Option<(usize, Option<f64>)>,
}
impl Played {
    /// Each state and how many seconds it stays. After the last one it is off, if that one was not an end already.
    pub fn new(list: Vec<(f64, State)>) -> Self {
        Self { list, at: None }
    }
    /// Listens for a second and a half and has heard this, the best first.
    pub fn says(choices: &[&str]) -> Self {
        Self::ends(State::Heard(
            choices.iter().map(|c| (*c).to_owned()).collect(),
        ))
    }
    /// The same with any end: [`State::Nothing`] or [`State::Cannot`]. Without a permission or a microphone it comes at once.
    pub fn ends(end: State) -> Self {
        let mut list = vec![(0.3, State::Opening)];
        let at_once = matches!(end, State::Cannot(w) if w != Why::Broken);
        if !at_once {
            list.push((1.5, State::Listening { level: 0.0 }));
            list.push((0.3, State::Thinking));
        }
        list.push((0.0, end));
        Self::new(list)
    }
    /// macOS asks for two seconds before it.
    pub fn asked_first(mut self) -> Self {
        self.list.insert(0, (2.0, State::Asking));
        self
    }
    /// Stays like this. An end comes once, as always.
    pub fn still(state: State) -> Self {
        Self::new(vec![(f64::INFINITY, state)])
    }
    /// One of each, with a name for the picture's file.
    pub fn every_state() -> Vec<(&'static str, State)> {
        let heard = |all: &[&str]| State::Heard(all.iter().map(|c| (*c).to_owned()).collect());
        vec![
            ("off", State::Off),
            ("asking", State::Asking),
            ("opening", State::Opening),
            ("listening-quiet", State::Listening { level: 0.1 }),
            ("listening-loud", State::Listening { level: 0.9 }),
            ("thinking", State::Thinking),
            ("heard-one", heard(&["Sam"])),
            ("heard-choices", heard(&["Ali", "Allie", "Aly"])),
            (
                "heard-longest",
                heard(&["Meredith", "Maryanne", "Marianne"]),
            ),
            ("nothing", State::Nothing),
            ("cannot-microphone", State::Cannot(Why::Microphone)),
            ("cannot-speech", State::Cannot(Why::Speech)),
            ("cannot-no-microphone", State::Cannot(Why::NoMicrophone)),
            ("cannot-not-on-this-mac", State::Cannot(Why::NotOnThisMac)),
            ("cannot-broken", State::Cannot(Why::Broken)),
        ]
    }
}
/// Like somebody saying a word or two: up and down, a little unevenly.
fn level(t: f64) -> f32 {
    let word = (t * 7.0).sin().abs() * (0.7 + 0.3 * (t * 17.0).sin());
    (0.1 + 0.85 * word).clamp(0.0, 1.0) as f32
}
impl Listen for Played {
    fn start(&mut self, _hints: &[&str]) {
        if self.at.is_none() {
            self.at = Some((0, None));
        }
    }
    /// Goes on with what comes after the listening; before it, it is off.
    fn stop(&mut self) {
        let Some((at, _)) = self.at else { return };
        let is_listening = |s: &State| matches!(s, State::Listening { .. });
        match self.list.get(at) {
            Some((_, s)) if is_listening(s) => {
                let more = self.list[at..]
                    .iter()
                    .take_while(|(_, s)| is_listening(s))
                    .count();
                self.at = Some((at + more, None));
            }
            Some((_, State::Asking | State::Opening)) => self.at = None,
            _ => {}
        }
    }
    fn cancel(&mut self) {
        self.at = None;
    }
    fn look(&mut self, now: f64) -> State {
        while let Some((at, since)) = self.at {
            let Some((seconds, state)) = self.list.get(at) else {
                break;
            };
            let since = since.unwrap_or(now);
            if matches!(
                state,
                State::Off | State::Heard(_) | State::Nothing | State::Cannot(_)
            ) {
                self.at = None;
                return state.clone();
            }
            if now - since >= *seconds {
                self.at = Some((at + 1, Some(since + seconds)));
                continue;
            }
            self.at = Some((at, Some(since)));
            return match state {
                // 0: let it move.
                State::Listening { level: 0.0 } => State::Listening {
                    level: level(now - since),
                },
                other => other.clone(),
            };
        }
        self.at = None;
        State::Off
    }
    fn is_on(&self) -> bool {
        self.at.is_some()
    }
}
