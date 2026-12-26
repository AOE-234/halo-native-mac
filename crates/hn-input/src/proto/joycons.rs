//! Which Joy-Cons play together. The same for both Switches, but one of each never makes a pair.
//!
//! * A left and a right one that connect become one controller. A pair that has played together finds itself again, whoever
//!   else is in the room; a Joy-Con whose partner is known waits for that one.
//! * One alone is held sideways. When half of a pair drops out, the other half stays upright: turning it in the middle of a
//!   match would turn the player's hands.
//! * SL and SR held for three seconds splits a pair. L on a left one and R on a right one, held together for three seconds,
//!   makes one.
use super::{Half, nintendo as n, switch1::alone};
use crate::{Kind, Motion, RawPad};
use std::time::Duration;

const HOLD: Duration = Duration::from_secs(3);
/// The number of a controller made of Joy-Cons.
pub type PadKey = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    New(PadKey),
    /// It has another name, or another half.
    Renamed(PadKey),
    Gone(PadKey),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Gesture {
    #[default]
    None,
    Split,
    Join,
}

#[derive(Debug)]
struct One {
    /// The connection it is read from.
    link: u64,
    two: bool,
    id: Option<String>,
    half: Half,
    pad: PadKey,
    gesture: Gesture,
    since: Duration,
    done: bool,
}
#[derive(Debug)]
struct Pad {
    key: PadKey,
    /// Held as a pair, also while one half is away.
    pair: bool,
    /// Split on purpose: nobody joins it by connecting.
    alone: bool,
}

#[derive(Debug, Default)]
pub struct JoyCons {
    ones: Vec<One>,
    pads: Vec<Pad>,
    next: PadKey,
    /// The left one's and the right one's id of each pair that played together, the newest last.
    partners: Vec<[String; 2]>,
    /// A match is on: see [`set_in_match`](Self::set_in_match).
    in_match: bool,
}

impl JoyCons {
    pub fn with_partners(partners: Vec<[String; 2]>) -> Self {
        Self {
            partners,
            ..Self::default()
        }
    }
    /// During a match holding L, R, SL or SR is play, so nothing is joined or split by it. One player would lose a seat.
    pub fn set_in_match(&mut self, on: bool) {
        self.in_match = on;
    }
    pub fn partners(&self) -> &[[String; 2]] {
        &self.partners
    }
    fn partner(&self, right: bool, id: &str) -> Option<&String> {
        let me = usize::from(right);
        self.partners
            .iter()
            .rfind(|p| p[me] == id)
            .map(|p| &p[1 - me])
    }
    fn remember(&mut self, pad: PadKey) {
        let of = |right| self.half(pad, right).and_then(|o| o.id.clone());
        if let (Some(left), Some(right)) = (of(false), of(true)) {
            self.partners.retain(|p| p[0] != left && p[1] != right);
            self.partners.push([left, right]);
            if self.partners.len() > 16 {
                self.partners.remove(0);
            }
        }
    }
    fn half(&self, pad: PadKey, right: bool) -> Option<&One> {
        self.ones
            .iter()
            .find(|o| o.pad == pad && o.half.right == right)
    }
    fn members(&self, pad: PadKey) -> impl Iterator<Item = &One> {
        self.ones.iter().filter(move |o| o.pad == pad)
    }
    fn pad(&mut self, key: PadKey) -> Option<&mut Pad> {
        self.pads.iter_mut().find(|p| p.key == key)
    }
    fn new_pad(&mut self, alone: bool) -> PadKey {
        self.next += 1;
        self.pads.push(Pad {
            key: self.next,
            pair: false,
            alone,
        });
        self.next
    }

    /// The pad a new one belongs to, if there is one.
    fn place(&self, right: bool, two: bool, id: Option<&str>) -> Option<PadKey> {
        let waiting = || {
            self.pads.iter().filter(|p| !p.alone).filter_map(|p| {
                let other = self.half(p.key, !right)?;
                (other.two == two && self.half(p.key, right).is_none()).then_some((p.key, other))
            })
        };
        let partner = id.and_then(|id| self.partner(right, id));
        let partner_of = |o: &One| {
            o.id.as_ref()
                .and_then(|o_id| self.partner(o.half.right, o_id))
        };
        waiting()
            .find(|(_, o)| {
                partner.is_some() && o.id.as_ref() == partner
                    || id.is_some() && partner_of(o).map(String::as_str) == id
            })
            .or_else(|| waiting().find(|(_, o)| partner.is_none() && partner_of(o).is_none()))
            .map(|(key, _)| key)
    }

    /// One Joy-Con's new state. Returns its pad, and what changed.
    pub fn update(
        &mut self,
        link: u64,
        two: bool,
        id: Option<&str>,
        half: Half,
        now: Duration,
    ) -> (PadKey, Vec<Change>) {
        let mut changes = vec![];
        let at = match self.ones.iter().position(|o| o.link == link) {
            Some(at) => at,
            None => {
                // Going into the charging grip, it is there twice for a moment: the new connection takes over.
                let twin = self.ones.iter().position(|o| {
                    id.is_some()
                        && o.id.as_deref() == id
                        && o.two == two
                        && o.half.right == half.right
                });
                let at = twin.unwrap_or_else(|| {
                    let pad = match self.place(half.right, two, id) {
                        Some(pad) => {
                            changes.push(Change::Renamed(pad));
                            pad
                        }
                        None => {
                            let pad = self.new_pad(false);
                            changes.push(Change::New(pad));
                            pad
                        }
                    };
                    self.ones.push(One {
                        link,
                        two,
                        id: id.map(str::to_owned),
                        half,
                        pad,
                        gesture: Gesture::None,
                        since: now,
                        done: false,
                    });
                    self.ones.len() - 1
                });
                self.ones[at].link = link;
                let pad = self.ones[at].pad;
                if self.members(pad).count() == 2 {
                    if let Some(p) = self.pad(pad) {
                        p.pair = true;
                    }
                    self.remember(pad);
                }
                at
            }
        };
        self.ones[at].half = half;
        self.gesture(at, now, &mut changes);
        (self.ones[at].pad, changes)
    }

    fn gesture(&mut self, at: usize, now: Duration, changes: &mut Vec<Change>) {
        let (key, right, bits) = (
            self.ones[at].pad,
            self.ones[at].half.right,
            self.ones[at].half.buttons,
        );
        let pair = self.pads.iter().any(|p| p.key == key && p.pair);
        let whole = self.members(key).count() == 2;
        let (rails, shoulder) = if right {
            (n::RIGHT_SL | n::RIGHT_SR, n::R)
        } else {
            (n::LEFT_SL | n::LEFT_SR, n::L)
        };
        let gesture = if pair && bits & rails == rails {
            Gesture::Split
        } else if !whole && bits & shoulder != 0 && bits & rails == 0 {
            Gesture::Join
        } else {
            Gesture::None
        };
        let one = &mut self.ones[at];
        // What was held during a match does not count when it ends either.
        if one.gesture != gesture || self.in_match {
            (one.gesture, one.since, one.done) = (gesture, now, self.in_match);
        }
        if gesture == Gesture::None || one.done || now.saturating_sub(one.since) < HOLD {
            return;
        }
        let two = one.two;
        if gesture == Gesture::Split {
            one.done = true;
            if let Some(p) = self.pad(key) {
                (p.pair, p.alone) = (false, true);
            }
            if whole {
                let new = self.new_pad(true);
                self.ones[at].pad = new;
                changes.push(Change::New(new));
            }
            changes.push(Change::Renamed(key));
            return;
        }
        // The other one, holding its own as long.
        let other = self.ones.iter().position(|o| {
            o.half.right != right
                && o.two == two
                && o.gesture == Gesture::Join
                && !o.done
                && now.saturating_sub(o.since) >= HOLD
                && self.members(o.pad).count() == 1
        });
        let Some(other) = other else { return };
        // The pad that is older stays, and with it its player.
        let (stays, moves) = if self.ones[other].pad < key {
            (other, at)
        } else {
            (at, other)
        };
        let (into, old) = (self.ones[stays].pad, self.ones[moves].pad);
        self.ones[moves].pad = into;
        self.pads.retain(|p| p.key != old);
        if let Some(p) = self.pad(into) {
            (p.pair, p.alone) = (true, false);
        }
        for i in [stays, moves] {
            self.ones[i].done = true;
        }
        self.remember(into);
        changes.extend([Change::Gone(old), Change::Renamed(into)]);
    }

    /// The connection is gone.
    pub fn remove(&mut self, link: u64) -> Option<Change> {
        let at = self.ones.iter().position(|o| o.link == link)?;
        let key = self.ones.remove(at).pad;
        if self.members(key).next().is_some() {
            return Some(Change::Renamed(key));
        }
        self.pads.retain(|p| p.key != key);
        Some(Change::Gone(key))
    }

    /// The pad's state as one whole controller. `None` when there is no such pad.
    pub fn state(&self, pad: PadKey) -> Option<RawPad> {
        let pair = self.pads.iter().find(|p| p.key == pad)?.pair;
        if !pair {
            return self.members(pad).next().map(|o| alone(&o.half));
        }
        // The half that is away is at rest.
        let of = |right| self.half(pad, right).map(|o| o.half).unwrap_or_default();
        let (left, right) = (of(false), of(true));
        Some(n::whole(
            left.buttons | right.buttons,
            left.stick,
            right.stick,
        ))
    }
    pub fn motion(&self, pad: PadKey) -> Option<Motion> {
        let one = self.half(pad, true).or_else(|| self.half(pad, false))?;
        let pair = self.pads.iter().find(|p| p.key == pad)?.pair;
        let motion = one.half.motion?;
        Some(if pair {
            motion
        } else {
            n::motion_sideways(one.half.right, motion)
        })
    }
    pub fn kind(&self, pad: PadKey) -> Kind {
        let pair = self.pads.iter().any(|p| p.key == pad && p.pair);
        match self
            .members(pad)
            .next()
            .map(|o| (pair, o.two, o.half.right))
        {
            Some((true, true, _)) => Kind::JoyCons2,
            Some((false, false, false)) => Kind::JoyConLeft,
            Some((false, false, true)) => Kind::JoyConRight,
            Some((false, true, false)) => Kind::JoyCon2Left,
            Some((false, true, true)) => Kind::JoyCon2Right,
            _ => Kind::JoyCons,
        }
    }
    /// The name its place is kept by: with the sides, so that either half brings the pair's place back.
    pub fn name(&self, pad: PadKey) -> &'static str {
        match self.kind(pad) {
            Kind::JoyCons2 => "Joy-Con 2 (L/R)",
            Kind::JoyCon2Left => "Joy-Con 2 (L)",
            Kind::JoyCon2Right => "Joy-Con 2 (R)",
            Kind::JoyConLeft => "Joy-Con (L)",
            Kind::JoyConRight => "Joy-Con (R)",
            _ => "Joy-Con (L/R)",
        }
    }
    pub fn ids(&self, pad: PadKey) -> Vec<String> {
        self.members(pad).filter_map(|o| o.id.clone()).collect()
    }
    pub fn rest(&self, pad: PadKey) -> [f32; 2] {
        let of = |right| self.half(pad, right).map_or(0., |o| o.half.rest);
        if self.pads.iter().any(|p| p.key == pad && p.pair) {
            [of(false), of(true)]
        } else {
            [of(false).max(of(true)), 0.]
        }
    }
    pub fn links(&self, pad: PadKey) -> Vec<u64> {
        self.members(pad).map(|o| o.link).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{super::testing::ms, *};
    use crate::button;

    fn half(right: bool, buttons: u32) -> Half {
        Half {
            right,
            buttons,
            stick: [0., 1.],
            rest: 0.07,
            motion: None,
        }
    }
    #[derive(Default)]
    struct Room(JoyCons);
    impl Room {
        fn put(
            &mut self,
            link: u64,
            right: bool,
            id: &str,
            buttons: u32,
            t: u64,
        ) -> (PadKey, Vec<Change>) {
            self.0
                .update(link, false, Some(id), half(right, buttons), ms(t))
        }
    }

    #[test]
    fn two_make_one_controller_and_stay_upright_when_one_drops_out() {
        let mut r = Room::default();
        assert_eq!(r.put(1, false, "l", n::DOWN, 0), (1, vec![Change::New(1)]));
        assert_eq!(
            (r.0.name(1), r.0.state(1).unwrap().left),
            ("Joy-Con (L)", [-1., 0.])
        );
        assert_eq!(r.put(2, true, "r", n::B, 1), (1, vec![Change::Renamed(1)]));
        let both = r.0.state(1).unwrap();
        assert_eq!(
            (both.buttons, both.left, both.right),
            (button::A | button::DOWN, [0., 1.], [0., 1.])
        );
        assert_eq!(
            (r.0.kind(1), r.0.ids(1).len(), r.0.rest(1)),
            (Kind::JoyCons, 2, [0.07; 2])
        );
        assert_eq!(r.0.remove(1), Some(Change::Renamed(1)));
        let one = r.0.state(1).unwrap();
        assert_eq!(
            (one.buttons, one.left, one.right, r.0.kind(1)),
            (button::A, [0., 0.], [0., 1.], Kind::JoyCons)
        );
        assert_eq!(r.put(3, false, "l", 0, 2), (1, vec![Change::Renamed(1)]));
        assert_eq!(
            (r.0.remove(3), r.0.remove(2)),
            (Some(Change::Renamed(1)), Some(Change::Gone(1)))
        );
        assert_eq!((r.0.remove(2), r.0.state(1)), (None, None));
    }

    #[test]
    fn partners_find_each_other_again() {
        let mut r = Room::default();
        for (link, right, id) in [
            (1, false, "l1"),
            (2, true, "r1"),
            (3, false, "l2"),
            (4, true, "r2"),
        ] {
            r.put(link, right, id, 0, 0);
        }
        for link in 1..=4 {
            r.0.remove(link);
        }
        // In another order: the right one of the second pair does not join the first's left one.
        let (a, _) = r.put(5, false, "l1", 0, 1);
        let (b, _) = r.put(6, true, "r2", 0, 1);
        assert_ne!(a, b);
        assert_eq!(r.put(7, false, "l2", 0, 1).0, b);
        // A stranger leaves the one that waits alone, too.
        let (c, _) = r.put(8, true, "new", 0, 1);
        assert!(c != a && r.put(9, true, "r1", 0, 1).0 == a);
        assert_eq!(r.0.partners().len(), 2);
        // The next evening.
        let mut later = Room(JoyCons::with_partners(r.0.partners().to_vec()));
        let (a, _) = later.put(1, false, "l1", 0, 0);
        assert_ne!(later.put(2, true, "r2", 0, 0).0, a);
    }

    #[test]
    fn holding_buttons_splits_and_joins() {
        let mut r = Room::default();
        r.put(1, false, "l", 0, 0);
        r.put(2, true, "r", n::RIGHT_SL | n::RIGHT_SR, 0);
        assert_eq!(r.put(2, true, "r", n::RIGHT_SL | n::RIGHT_SR, 2999).1, []);
        let (new, changes) = r.put(2, true, "r", n::RIGHT_SL | n::RIGHT_SR, 3000);
        assert_eq!(
            (new, changes),
            (2, vec![Change::New(2), Change::Renamed(1)])
        );
        assert_eq!(
            (r.0.kind(1), r.0.kind(2)),
            (Kind::JoyConLeft, Kind::JoyConRight)
        );
        // Once for each time it is held.
        assert_eq!(r.put(2, true, "r", n::RIGHT_SL | n::RIGHT_SR, 9000).1, []);
        // Both have to hold for the whole time.
        r.put(1, false, "l", n::L, 10_000);
        r.put(2, true, "r", n::R, 12_000);
        assert_eq!(r.put(1, false, "l", n::L, 13_500).1, []);
        let (pad, changes) = r.put(2, true, "r", n::R, 15_000);
        assert_eq!(
            (pad, changes),
            (1, vec![Change::Gone(2), Change::Renamed(1)])
        );
        assert_eq!(r.0.kind(1), Kind::JoyCons);
    }

    #[test]
    fn nobody_loses_a_seat_by_holding_buttons_in_a_match() {
        let mut r = Room::default();
        r.0.set_in_match(true);
        // Two players with one half each, and L and R held for a long time.
        r.put(1, false, "l", n::LEFT_SL | n::LEFT_SR, 0);
        r.0.update(2, true, Some("r2"), half(true, n::R), ms(0));
        r.put(3, true, "r", n::RIGHT_SL | n::RIGHT_SR, 0);
        for t in [4000, 9000] {
            assert_eq!(r.put(1, false, "l", n::LEFT_SL | n::LEFT_SR, t).1, []);
            assert_eq!(r.put(3, true, "r", n::RIGHT_SL | n::RIGHT_SR, t).1, []);
        }
        assert_eq!(r.0.kind(1), Kind::JoyCons);
        // The match ends with the buttons still down: they have to be let go first.
        r.0.set_in_match(false);
        let held = n::RIGHT_SL | n::RIGHT_SR;
        assert_eq!(r.put(3, true, "r", held, 20_000).1, []);
        r.put(3, true, "r", 0, 20_001);
        r.put(3, true, "r", held, 20_002);
        assert_eq!(r.put(3, true, "r", held, 23_002).1.len(), 2);
    }

    #[test]
    fn a_split_joy_con_is_not_joined_by_connecting_and_generations_do_not_mix() {
        let mut r = Room::default();
        r.put(1, false, "l", 0, 0);
        assert_eq!(r.0.update(2, true, Some("r2"), half(true, 0), ms(0)).0, 2);
        assert_eq!(r.0.kind(2), Kind::JoyCon2Right);
        r.put(3, true, "r", 0, 0);
        r.0.remove(3);
        for t in [1, 4000] {
            r.put(1, false, "l", n::LEFT_SL | n::LEFT_SR, t);
        }
        assert_eq!(r.0.kind(1), Kind::JoyConLeft);
        assert_eq!(r.put(4, true, "x", 0, 5000).0, 3);
    }

    #[test]
    fn into_the_charging_grip_and_out_again_it_is_still_one() {
        let mut r = Room::default();
        r.put(1, false, "l", 0, 0);
        r.put(2, true, "r", 0, 0);
        assert_eq!(r.put(3, false, "l", n::UP, 1), (1, vec![]));
        assert_eq!(r.0.links(1), [3, 2]);
        assert_eq!(r.0.remove(1), None); // the old connection ends late
        assert_eq!(r.0.state(1).unwrap().buttons, button::UP);
    }
}
