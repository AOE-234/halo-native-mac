//! Only the shipping lobby installs a live listener. Tests install Played.
//! The page owns insertion and choice. The Desk owns the one cancellable session.
use crate::{Desk, Key, Room, ScreenPage, Typing, Zone};
use hn_voice::{Listen, State, Why};

#[derive(Default)]
pub(super) struct Listener(Option<Box<dyn Listen + Send>>);
impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Listener")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    Start,
    Stop,
    Cancel,
}

impl Desk {
    pub fn listen_with(&mut self, listener: impl Listen + Send + 'static) {
        self.listener.cancel();
        self.listener.0 = Some(Box::new(listener));
    }
    /// Leave Apple's first permission question up. Changing to any other app
    /// or a sleeping display cancels the session.
    pub fn permission_panel(&mut self, on: bool) {
        self.permission_panel = on;
    }
}
impl Listener {
    pub(super) fn cancel(&mut self) {
        if let Some(v) = &mut self.0
            && v.is_on()
        {
            v.cancel();
        }
    }
    pub(super) fn update(&mut self, room: &mut Room, panel: bool) -> bool {
        let Some(t) = &mut room.typing else {
            self.cancel();
            return false;
        };
        if room.page != ScreenPage::Keyboard
            || room.in_game
            || room.connecting.launching
            || room.away
            || !(room.connecting.in_front || panel && matches!(t.speech, State::Asking))
        {
            self.cancel();
            let changed = t.active();
            t.order = None;
            t.speech = State::Off;
            return changed;
        }
        let now = room.now;
        let mut changed = false;
        if let Some(since) = t.shake {
            changed = true;
            if now - since >= 0.32 {
                t.shake = None;
            }
        }
        if let Some(order) = t.order.take() {
            let Some(v) = &mut self.0 else {
                t.speech = State::Cannot(Why::Broken);
                return true;
            };
            changed = true;
            match order {
                Order::Start => {
                    let hints: Vec<_> = room.names.iter().filter_map(Option::as_deref).collect();
                    v.start(&hints);
                }
                Order::Stop => v.stop(),
                Order::Cancel => {
                    v.cancel();
                    t.speech = State::Off;
                    return true;
                }
            }
        }
        let Some(v) = &mut self.0 else { return changed };
        if !v.is_on() {
            if t.active() {
                t.speech = State::Off;
                return true;
            }
            return changed;
        }
        let mut state = v.look(now);
        if !room.connecting.in_front && !matches!(state, State::Asking) {
            v.cancel();
            state = State::Off;
        }
        match state {
            State::Heard(words) => {
                t.speech = State::Off;
                t.hear(words);
                if t.choices.len() > 1 {
                    room.cursor = room
                        .actions()
                        .iter()
                        .position(|z| *z == Zone::Key(Key::Choice(0)))
                        .unwrap_or(0);
                } else {
                    room.cursor_on_key(Key::Done);
                }
                return true;
            }
            State::Nothing => {
                t.shake = Some(now);
                t.speech = State::Off;
                return true;
            }
            State::Listening { ref mut level } => {
                *level = ((*level).clamp(0., 1.) * 12.).round() / 12.;
            }
            _ => {}
        }
        changed |= t.speech != state;
        t.speech = state;
        changed
    }
}
impl Typing {
    pub(crate) fn active(&self) -> bool {
        matches!(
            self.speech,
            State::Asking | State::Opening | State::Listening { .. } | State::Thinking
        )
    }
    pub(crate) fn hear(&mut self, words: Vec<String>) {
        self.choices.clear();
        self.inserted = 0;
        for word in words.into_iter().take(hn_voice::CHOICES) {
            let room = crate::LETTERS.saturating_sub(self.text.len());
            let mut word: String = word
                .trim()
                .trim_end_matches('.')
                .chars()
                .take(room)
                .collect();
            if let Some(first) = word.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            if !word.is_empty() && !self.choices.contains(&word) {
                self.choices.push(word);
            }
        }
        self.choose(0);
        if self.choices.len() == 1 {
            self.choices.clear();
        }
    }
    /// Replace just the previous transcription. Letters on either side never move out.
    pub(crate) fn choose(&mut self, index: usize) {
        if let Some(word) = self.choices.get(index) {
            let start = self.at - self.inserted;
            self.text.splice(start..self.at, word.chars());
            self.inserted = word.chars().count();
            self.at = start + self.inserted;
        }
    }
}
