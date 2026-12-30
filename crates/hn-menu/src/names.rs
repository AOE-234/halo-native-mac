//! What the players are called: P1 to P4 until somebody types a name, letter by letter, on a keyboard on the screen.
//! [`Places::names`](crate::Places::names) keeps them in a file of their own.
use crate::desk::speech::Order;
use crate::{Command, Room, ScreenPage, Zone};
use hn_voice::State;

/// Letters in a name.
pub const LETTERS: usize = 8;
/// What each of the four players has typed.
pub type Names = [Option<String>; 4];

/// Which letters the keys have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    Capitals,
    Small,
    Signs,
}
impl Layer {
    fn rows(self) -> [&'static str; 4] {
        match self {
            Self::Capitals => ["1234567890-", "QWERTYUIOP/", "ASDFGHJKL:'", "ZXCVBNM,.?!"],
            Self::Small => ["1234567890-", "qwertyuiop/", "asdfghjkl:'", "zxcvbnm,.?!"],
            Self::Signs => ["1234567890-", "@#&*()[]+=_", ";\"$~^{}<>", ",.?!"],
        }
    }
}
fn is_letter(c: char) -> bool {
    let layers = [Layer::Capitals, Layer::Small, Layer::Signs];
    c == ' ' || layers.iter().any(|l| l.rows().concat().contains(c))
}
/// A name as it is kept: only what the keys can write, and none at all when nothing is left of it.
pub fn clean(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| is_letter(*c))
        .take(LETTERS)
        .collect();
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Letter(char),
    Space,
    Microphone,
    Choice(usize),
    Delete,
    /// The place in the name, one letter back or on.
    Left,
    Right,
    /// Capitals and small letters.
    Shift,
    Signs,
    Cancel,
    Done,
}
/// Where a key is: its left edge and width in letters, and its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub key: Key,
    pub x: f64,
    pub row: usize,
    pub width: f64,
}
impl Place {
    fn middle(&self) -> f64 {
        self.x + self.width / 2.
    }
}

/// A name that is being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Typing {
    /// Whose name it is.
    pub seat: usize,
    /// Only this player's controller types.
    by: Option<usize>,
    pub text: Vec<char>,
    /// The next letter goes before this one.
    pub at: usize,
    pub layer: Layer,
    /// Up and down stay below this place, also past a wide key.
    column: f64,
    pub speech: State,
    pub(crate) order: Option<Order>,
    pub(crate) shake: Option<f64>,
    pub(crate) inserted: usize,
    pub choices: Vec<String>,
}
impl Typing {
    fn new(seat: usize, by: Option<usize>, name: &str) -> Self {
        let text: Vec<char> = name.chars().collect();
        Self {
            seat,
            by,
            at: text.len(),
            text,
            layer: Layer::default(),
            column: 4.5,
            speech: State::Off,
            order: None,
            shake: None,
            inserted: 0,
            choices: vec![],
        }
    }
    pub fn keys(&self) -> Vec<Place> {
        let mut all = vec![];
        let mut put = |key, x, row, width| all.push(Place { key, x, row, width });
        let rows = self.layer.rows();
        for (row, letters) in rows.iter().enumerate() {
            // The signs at the end of the last row stay where they are.
            let first = if row == 3 { 11 - letters.len() } else { 0 };
            for (n, letter) in letters.chars().enumerate() {
                put(Key::Letter(letter), (first + n) as f64, row, 1.);
            }
            match row {
                0 => put(Key::Delete, 11., row, 2.),
                1 => {
                    put(Key::Left, 11., row, 1.);
                    put(Key::Right, 12., row, 1.)
                }
                2 => put(Key::Cancel, 11., row, 2.),
                _ => put(Key::Done, 11., row, 2.),
            }
        }
        put(Key::Shift, 0., 4, 2.);
        put(Key::Signs, 2., 4, 2.);
        put(Key::Space, 4., 4, 6.);
        put(Key::Microphone, 10., 4, 3.);
        let n = self.choices.len();
        for i in 0..n {
            let width = 13. / n as f64;
            put(Key::Choice(i), i as f64 * width, 5, width);
        }
        all
    }
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
    fn write(&mut self, letter: char) {
        if self.text.len() < LETTERS && is_letter(letter) {
            self.text.insert(self.at, letter);
            self.at += 1;
        }
    }
    fn delete(&mut self) {
        if self.at > 0 {
            self.at -= 1;
        }
        if self.at < self.text.len() {
            self.text.remove(self.at);
        }
    }
    fn step(&mut self, by: isize) {
        self.at = self.at.saturating_add_signed(by).min(self.text.len())
    }
    /// The key beside, above or below key `from`, round and round.
    fn beside(&mut self, from: usize, x: isize, y: isize) -> usize {
        let keys = self.keys();
        let Some(here) = keys.get(from) else { return 0 };
        let there = |row| keys.iter().enumerate().filter(move |(_, k)| k.row == row);
        if y != 0 {
            let row = (here.row as isize + y.signum()).rem_euclid(if self.choices.is_empty() {
                5
            } else {
                6
            }) as usize;
            let away = |k: &Place| (k.middle() - self.column).abs();
            let inside = |k: &Place| k.x <= self.column && self.column <= k.x + k.width;
            let best = there(row).min_by(|(_, a), (_, b)| {
                (!inside(a), away(a))
                    .partial_cmp(&(!inside(b), away(b)))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            return best.map_or(from, |(n, _)| n);
        }
        let row: Vec<usize> = there(here.row).map(|(n, _)| n).collect();
        let at = row.iter().position(|n| *n == from).unwrap_or(0) as isize;
        let next = row[(at + x).rem_euclid(row.len() as isize) as usize];
        self.column = keys[next].middle();
        next
    }
}

impl Room {
    /// What stands below a player's picture.
    pub fn called(&self, i: usize) -> String {
        let name = self.names.get(i).cloned().flatten();
        name.unwrap_or_else(|| format!("P{}", i + 1))
    }
    /// Lets player `by` type the name of the player whose page is open.
    pub(crate) fn open_keyboard(&mut self, by: Option<usize>) {
        let seat = self.seat;
        if self.in_game || seat >= self.party.seats.len() {
            return;
        }
        let name = self.names[seat].clone().unwrap_or_default();
        self.typing = Some(Typing::new(seat, by, &name));
        self.open(ScreenPage::Keyboard);
        self.cursor_on_key(Key::Letter('G'));
    }
    pub(crate) fn cursor_on_key(&mut self, key: Key) {
        let mut keys = self.actions().into_iter();
        self.cursor = keys.position(|z| z == Zone::Key(key)).unwrap_or(0);
    }
    /// Somebody else's controller does not type here, as long as the one that does is there.
    pub(crate) fn is_not_typing(&self, who: Option<usize>) -> bool {
        let by = self.typing.as_ref().and_then(|t| t.by);
        self.page == ScreenPage::Keyboard
            && by.is_some_and(|by| {
                let there = self.party.seats.get(by).is_some_and(|s| s.online);
                there && who != Some(by)
            })
    }
    pub(crate) fn move_on_keys(&mut self, x: isize, y: isize) {
        if let Some(typing) = &mut self.typing {
            self.cursor = typing.beside(self.cursor, x, y);
            if let Some(Place {
                key: Key::Choice(index),
                ..
            }) = typing.keys().get(self.cursor)
            {
                typing.choose(*index);
            }
        }
    }
    /// The button that means "back" deletes, and leaves when there is nothing left to delete.
    pub(crate) fn back_from_keys(&mut self) {
        if let Some(typing) = &mut self.typing
            && typing.active()
        {
            typing.order = Some(Order::Cancel);
            self.commands.push(Command::Refresh);
            return;
        }
        if let Some(typing) = &mut self.typing
            && !typing.choices.is_empty()
        {
            let start = typing.at - typing.inserted;
            typing.text.drain(start..typing.at);
            typing.at = start;
            typing.inserted = 0;
            typing.choices.clear();
            self.cursor_on_key(Key::Microphone);
            self.commands.push(Command::Refresh);
            return;
        }
        let empty = self.typing.as_ref().is_none_or(|t| t.text.is_empty());
        self.press_key(if empty { Key::Cancel } else { Key::Delete })
    }
    pub(crate) fn press_key(&mut self, key: Key) {
        let Some(typing) = self.typing.as_mut() else {
            return;
        };
        if key == Key::Microphone {
            if typing.active() {
                typing.order = Some(Order::Stop);
            } else if typing.text.len() == LETTERS {
                typing.shake = Some(self.now);
            } else {
                typing.choices.clear();
                typing.shake = None;
                typing.speech = State::Opening;
                typing.order = Some(Order::Start);
            }
            self.cursor_on_key(Key::Microphone);
            self.commands.push(Command::Refresh);
            return;
        }
        if typing.active() {
            typing.order = Some(Order::Cancel);
        }
        if let Key::Choice(index) = key {
            typing.choose(index);
            typing.choices.clear();
            self.cursor_on_key(Key::Done);
            self.commands.push(Command::Refresh);
            return;
        }
        if !typing.choices.is_empty() {
            typing.choices.clear();
            if self.cursor >= typing.keys().len() {
                self.cursor = 0;
            }
        }
        match key {
            Key::Microphone | Key::Choice(_) => return,
            Key::Letter(letter) => typing.write(letter),
            Key::Space => typing.write(' '),
            Key::Delete => typing.delete(),
            Key::Left => typing.step(-1),
            Key::Right => typing.step(1),
            Key::Shift | Key::Signs => {
                let turned = match (key, typing.layer) {
                    (Key::Signs, Layer::Signs) | (Key::Shift, Layer::Small) => Layer::Capitals,
                    (Key::Signs, _) => Layer::Signs,
                    _ => Layer::Small,
                };
                // The cursor stays where it is, though the letters under it are others.
                let place = |t: &Typing, n: usize| t.keys().get(n).map(|k| (k.x, k.row));
                let before = place(typing, self.cursor);
                typing.layer = turned;
                let count = typing.keys().len();
                let mut same = (0..count).filter(|n| place(typing, *n) == before);
                self.cursor = same.next().unwrap_or(0);
            }
            Key::Cancel | Key::Done => {
                if key == Key::Done {
                    self.names[typing.seat] = clean(&typing.text());
                    self.cards.names.clone_from(&self.names);
                }
                self.seat = typing.seat;
                self.typing = None;
                self.open(ScreenPage::Controls);
                self.cursor = self
                    .actions()
                    .iter()
                    .position(|z| *z == Zone::Name)
                    .unwrap_or(0);
            }
        }
        self.commands.push(Command::Refresh);
    }
    /// A letter from the Mac's own keyboard.
    pub(crate) fn type_letter(&mut self, letter: char) {
        if let Some(typing) = &mut self.typing {
            if typing.active() {
                typing.order = Some(Order::Cancel);
            }
            typing.choices.clear();
            if self.cursor >= typing.keys().len() {
                self.cursor = 0;
            }
            typing.write(letter)
        }
        self.commands.push(Command::Refresh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_only_what_the_keys_can_write() {
        assert_eq!(clean("  Ali  "), Some("Ali".into()));
        assert_eq!(clean("ABCDEFGHIJ"), Some("ABCDEFGH".into()));
        for nothing in ["", "   ", "\n\u{7}", "%"] {
            assert_eq!(clean(nothing), None, "{nothing:?}");
        }
    }
    #[test]
    fn every_key_is_reached_and_none_is_there_twice() {
        for layer in [Layer::Capitals, Layer::Small, Layer::Signs] {
            let mut typing = Typing::new(0, None, "");
            typing.layer = layer;
            let keys = typing.keys();
            for (n, key) in keys.iter().enumerate() {
                assert!(keys[..n].iter().all(|k| k.key != key.key), "{key:?}");
            }
            let mut seen = vec![0];
            let mut next = vec![0];
            while let Some(from) = next.pop() {
                for (x, y) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    typing.column = keys[from].middle();
                    let to = typing.beside(from, x, y);
                    if !seen.contains(&to) {
                        seen.push(to);
                        next.push(to);
                    }
                }
            }
            assert_eq!(seen.len(), keys.len(), "{layer:?}");
        }
    }
    #[test]
    fn past_a_wide_key_the_cursor_comes_back_to_its_column() {
        let mut typing = Typing::new(0, None, "");
        let at = |t: &Typing, key| t.keys().iter().position(|k| k.key == key).unwrap();
        let mut n = at(&typing, Key::Letter('L'));
        n = typing.beside(n, 1, 0);
        n = typing.beside(n, -1, 0);
        for _ in 0..5 {
            n = typing.beside(n, 0, 1);
        }
        assert_eq!(n, at(&typing, Key::Letter('L')));
    }
}
