//! Who sits where: players 1 to 4, and the controllers that wait. No Apple type, no clock and no device in here.
//!
//! After Smash Native's `pad_slots.h`, with Halo's four places:
//! * A controller that connects gets back the place it had, known by its own address or serial number, else by its name.
//!   A pair of Joy-Cons gets it back whichever half returns first.
//! * Otherwise it takes the lowest free place, as in Windows, so two players are always players 1 and 2.
//! * Unplugging moves nobody else. The place stays free for the controller that left until another one needs it.
//! * A fifth controller waits, and takes a place that has come free when one of its buttons is pressed.
//! * While the places are being chosen anew ([`Seating::begin_reorder`]) the first to press a button is player 1, the
//!   next player 2. Whoever has pressed nothing by the end goes back to where they were, or to what is left.
use crate::{DeviceId, PLAYERS};

/// Which controller each player has.
pub type Table = [Option<DeviceId>; PLAYERS];

/// What a controller can be known by when it comes back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Who {
    /// Bluetooth addresses or serial numbers. A pair of Joy-Cons has two. Apple's framework gives none.
    pub ids: Vec<String>,
    pub name: String,
}
impl Who {
    pub fn named(name: &str) -> Self {
        Self {
            ids: vec![],
            name: name.to_owned(),
        }
    }
    /// The Joy-Cons a name stands for: 1 left, 2 right, 3 both. 0 for any other controller.
    fn joy_cons(&self) -> u8 {
        let Some((_, sides)) = self.name.split_once("Joy-Con") else {
            return 0;
        };
        match sides.trim_start_matches(" 2").trim() {
            "(L)" => 1,
            "(R)" => 2,
            "(L/R)" => 3,
            _ => 0,
        }
    }
    /// 0: somebody else. The larger, the surer.
    fn likeness(&self, other: &Self) -> u8 {
        if self.ids.iter().any(|id| other.ids.contains(id)) {
            3
        } else if !self.name.is_empty() && self.name == other.name {
            2
        } else {
            u8::from(self.joy_cons() & other.joy_cons() != 0)
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Seat {
    who: Option<DeviceId>,
    /// The controller that sits here, or sat here last.
    last: Option<Who>,
}

#[derive(Clone, Debug, Default)]
pub struct Seating {
    seats: [Seat; PLAYERS],
    /// While places are chosen anew: who sat where before, and who still holds a button from before it began.
    reorder: Option<(Table, Vec<DeviceId>)>,
}

impl Seating {
    pub fn table(&self) -> Table {
        self.seats.each_ref().map(|s| s.who)
    }
    pub fn player_of(&self, id: DeviceId) -> Option<usize> {
        self.seats.iter().position(|s| s.who == Some(id))
    }
    pub fn is_reordering(&self) -> bool {
        self.reorder.is_some()
    }

    fn sit(&mut self, player: usize, id: DeviceId, who: &Who) -> usize {
        self.seats[player] = Seat {
            who: Some(id),
            last: Some(who.clone()),
        };
        player
    }
    fn lowest_free(&self) -> Option<usize> {
        self.seats.iter().position(|s| s.who.is_none())
    }

    /// Gives a controller a place, if there is one. During a reorder nobody gets one without a press.
    pub fn take(&mut self, id: DeviceId, who: &Who) -> Option<usize> {
        if let Some(player) = self.player_of(id) {
            return Some(player);
        }
        if self.is_reordering() {
            return None;
        }
        let likeness = |s: &Seat| {
            let last = s.last.as_ref().filter(|_| s.who.is_none());
            last.map_or(0, |last| last.likeness(who))
        };
        let mut best = (0, None);
        for (player, seat) in self.seats.iter().enumerate() {
            let like = likeness(seat);
            if like > best.0 {
                best = (like, Some(player));
            }
        }
        let player = best.1.or_else(|| self.lowest_free())?;
        Some(self.sit(player, id, who))
    }

    /// A controller without a place holds these buttons now. Returns its place if that press got it one.
    pub fn press(&mut self, id: DeviceId, who: &Who, pressed: bool) -> Option<usize> {
        if self.player_of(id).is_some() {
            return None;
        }
        let Some((_, held)) = &mut self.reorder else {
            return pressed.then(|| self.take(id, who)).flatten();
        };
        if let Some(at) = held.iter().position(|h| *h == id) {
            // Held since before: it has to be let go first.
            if !pressed {
                held.remove(at);
            }
            return None;
        }
        let player = pressed.then(|| self.lowest_free()).flatten()?;
        Some(self.sit(player, id, who))
    }

    /// The controller is gone. Returns the place it had.
    pub fn leave(&mut self, id: DeviceId) -> Option<usize> {
        if let Some((before, held)) = &mut self.reorder {
            held.retain(|h| *h != id);
            before
                .iter_mut()
                .filter(|b| **b == Some(id))
                .for_each(|b| *b = None);
        }
        let player = self.player_of(id)?;
        self.seats[player].who = None;
        Some(player)
    }

    /// Puts a controller in a place. Whoever sits there takes the place it had, or waits if it had none. Returns the one
    /// who now waits.
    pub fn claim(&mut self, id: DeviceId, who: &Who, player: usize) -> Option<DeviceId> {
        if player >= PLAYERS || self.player_of(id) == Some(player) {
            return None;
        }
        match self.player_of(id) {
            Some(from) => {
                self.swap(from, player);
                None
            }
            None => {
                let out = self.seats[player].who;
                self.sit(player, id, who);
                out
            }
        }
    }
    /// Two players trade places, controllers and all.
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < PLAYERS && b < PLAYERS {
            self.seats.swap(a, b);
        }
    }
    /// A pair of Joy-Cons lost or got a half: the place is theirs under the new name.
    pub fn rename(&mut self, id: DeviceId, who: &Who) {
        if let Some(player) = self.player_of(id) {
            self.seats[player].last = Some(who.clone());
        }
    }

    /// Everybody stands up. `held`: the controllers with a button down at this moment.
    pub fn begin_reorder(&mut self, held: Vec<DeviceId>) {
        if self.reorder.is_none() {
            self.reorder = Some((self.table(), held));
            self.seats = Default::default();
        }
    }
    /// `waiting`: every controller without a place, in the order they connected.
    pub fn end_reorder(&mut self, waiting: &[(DeviceId, Who)]) {
        let Some((before, _)) = self.reorder.take() else {
            return;
        };
        let was = |id: &DeviceId| before.iter().position(|b| b.as_ref() == Some(id));
        // Those who had a place first, so that a controller that had to wait before cannot take it now.
        for (id, who) in waiting.iter().filter(|(id, _)| was(id).is_some()) {
            let old = was(id).filter(|&p| self.seats[p].who.is_none());
            if let Some(player) = old.or_else(|| self.lowest_free()) {
                self.sit(player, *id, who);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> DeviceId {
        DeviceId::for_tests(n)
    }
    fn who(name: &str, ids: &[&str]) -> Who {
        Who {
            ids: ids.iter().map(|i| i.to_string()).collect(),
            name: name.into(),
        }
    }

    #[test]
    fn a_controller_gets_its_own_place_back() {
        let mut s = Seating::default();
        // Two of one kind, told apart by their addresses.
        let (a, b) = (
            who("Pro Controller", &["aa"]),
            who("Pro Controller", &["bb"]),
        );
        assert_eq!(s.take(id(1), &a), Some(0));
        assert_eq!(s.take(id(2), &b), Some(1));
        assert_eq!((s.leave(id(1)), s.leave(id(2))), (Some(0), Some(1)));
        assert_eq!(s.take(id(3), &b), Some(1));
        assert_eq!(s.take(id(4), &a), Some(0));
        // Leaving twice, or never having been there, changes nothing.
        assert_eq!(s.leave(id(1)), None);
        assert_eq!(s.table(), [Some(id(4)), Some(id(3)), None, None]);
    }

    #[test]
    fn a_pair_of_joy_cons_gets_its_place_back_by_either_half() {
        let mut s = Seating::default();
        s.take(id(1), &Who::named("Xbox"));
        s.take(id(2), &who("Joy-Con (L/R)", &["l", "r"]));
        s.take(id(3), &Who::named("DualSense"));
        s.leave(id(1));
        s.leave(id(2));
        assert_eq!(s.take(id(4), &who("Joy-Con (R)", &["r"])), Some(1));
        s.rename(id(4), &who("Joy-Con (L/R)", &["l", "r"]));
        s.leave(id(4));
        // Without addresses the sides are enough. A left and a right one that play alone share nothing.
        assert_eq!(s.take(id(5), &Who::named("Joy-Con (L)")), Some(1));
        s.leave(id(5));
        assert_eq!(s.take(id(6), &Who::named("Joy-Con (R)")), Some(0));
    }

    #[test]
    fn a_fifth_waits_and_a_press_gets_it_a_free_place() {
        let mut s = Seating::default();
        for n in 0..4 {
            assert_eq!(s.take(id(n), &Who::named("Xbox")), Some(n as usize));
        }
        let fifth = Who::named("DualSense");
        assert_eq!(s.take(id(9), &fifth), None);
        assert_eq!(s.press(id(9), &fifth, true), None);
        s.leave(id(2));
        assert_eq!(s.press(id(9), &fifth, false), None);
        assert_eq!(s.press(id(9), &fifth, true), Some(2));
        assert_eq!(s.press(id(9), &fifth, true), None);
    }

    #[test]
    fn places_can_be_claimed_and_swapped() {
        let mut s = Seating::default();
        let x = Who::named("Xbox");
        for n in 0..4 {
            s.take(id(n), &x);
        }
        assert_eq!(s.claim(id(3), &x, 0), None);
        assert_eq!(s.table(), [3, 1, 2, 0].map(|n| Some(id(n))));
        // One who waited puts another out.
        assert_eq!(s.claim(id(7), &x, 1), Some(id(1)));
        assert_eq!(s.player_of(id(1)), None);
        assert_eq!(s.claim(id(7), &x, 9), None);
        s.swap(0, 3);
        s.swap(0, 8);
        assert_eq!(s.table(), [0, 7, 2, 3].map(|n| Some(id(n))));
    }

    #[test]
    fn the_first_to_press_is_player_one_in_a_reorder() {
        let mut s = Seating::default();
        let x = Who::named("Xbox");
        for n in 0..3 {
            s.take(id(n), &x);
        }
        // Player 1 pressed the button that began it and still holds it.
        s.begin_reorder(vec![id(0)]);
        assert_eq!(s.table(), [None; 4]);
        assert_eq!(s.press(id(0), &x, true), None);
        assert_eq!(s.press(id(2), &x, true), Some(0));
        assert_eq!(s.press(id(0), &x, false), None);
        assert_eq!(s.press(id(0), &x, true), Some(1));
        // One that connects now waits for its press as well.
        assert_eq!(s.take(id(5), &x), None);
        // Controller 1 pressed nothing: its old place 2 is taken, so it gets the lowest left.
        s.end_reorder(&[(id(1), x.clone()), (id(5), x.clone())]);
        assert_eq!(s.table(), [Some(id(2)), Some(id(0)), Some(id(1)), None]);
        assert!(!s.is_reordering());
        // A reorder nobody takes part in changes nothing, and one who leaves during it is forgotten.
        s.begin_reorder(vec![]);
        s.leave(id(0));
        s.end_reorder(&[(id(1), x.clone()), (id(2), x)]);
        assert_eq!(s.table(), [Some(id(2)), None, Some(id(1)), None]);
    }
}
