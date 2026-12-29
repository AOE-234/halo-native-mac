//! Who reads a controller: Apple's framework or our own code, never both. One controller in two places would be two
//! players, or one player whose buttons count twice.
//!
//! Apple gives its controllers no serial number or address, so the two lists can only be compared by name and by number.
//! After Smash Native's `pad_hid_mac.h`:
//! * Microsoft's, Sony's and Nintendo's controllers belong to Apple's framework. So does every controller it lists by name.
//! * One it promises to list but has not after two seconds is ours, and goes back when it is listed after all (an 8BitDo
//!   Ultimate 2C does this).
//! * One it does not know is ours at once.
//! * Identical controllers: two Pro Controllers on cables are listed as one. When there are more alive than listed for three
//!   seconds, all of them are ours and Apple's stay unread, until it lists them all.
//! * A Pro Controller or a virtual controller whose listed twin stays silent while its own reports show a press is ours.
//! * Joy-Cons and Switch 2 controllers are always ours. What Apple shows of them is left unread once ours have reported.
//!
//! What the waiting showed is kept from one run to the next in the same program ([`Learned`]), so nobody waits for it twice.
use std::{collections::BTreeSet, time::Duration};

const PROMISED: Duration = Duration::from_secs(2);
const TWINS: Duration = Duration::from_secs(3);
const SILENT: Duration = Duration::from_millis(200);
/// macOS can keep a dead entry of a Pro Controller. A live one reports all the time.
const ALIVE: Duration = Duration::from_secs(1);

const PRO: (u16, u16) = (0x057e, 0x2009);

/// A controller as it is on USB or Bluetooth.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub link: u64,
    pub model: (u16, u16),
    pub name: String,
    /// Of a kind that only we read: a DualShock 3, a Steam Controller.
    pub own: bool,
    /// `GCController.supportsHIDDevice` said yes.
    pub promised: bool,
    /// Made by a program.
    pub simulated: bool,
    /// It is a keyboard or a mouse as well: looking at it would make macOS ask for permission.
    pub composite: bool,
    pub came: Duration,
    /// Its last report.
    pub heard: Option<Duration>,
    /// Its last fresh press while it belonged to Apple and the app was in front.
    pub pressed: Option<Duration>,
    /// The Joy-Cons in it: 1 left, 2 right.
    pub sides: u8,
}
/// A controller as Apple's framework lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub id: u64,
    pub category: String,
    pub name: String,
    /// Anything ever came from it.
    pub moved: bool,
    /// It has motors as far as Apple's framework knows.
    pub haptics: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Links that we read.
    pub ours: Vec<u64>,
    /// Apple's controllers that are not to be read.
    pub unread: Vec<u64>,
    /// Ask again after this long at the latest, even if nothing happens.
    pub again: Option<Duration>,
}

/// Controllers that turned out to be ours only after a wait, by their links. macOS gives a device another number each time
/// it is plugged in, so a number never comes to mean another controller.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Learned {
    /// Promised, and never listed.
    pub late: BTreeSet<u64>,
    /// Identical ones, of which Apple lists fewer.
    pub twins: BTreeSet<u64>,
    /// Wired Xbox controllers that no driver of macOS wants.
    pub wired: BTreeSet<u64>,
}
impl Learned {
    pub const NOTHING: Self = Self {
        late: BTreeSet::new(),
        twins: BTreeSet::new(),
        wired: BTreeSet::new(),
    };
    pub fn forget(&mut self, link: u64) {
        for kind in [&mut self.late, &mut self.twins, &mut self.wired] {
            kind.remove(&link);
        }
    }
}

#[derive(Debug, Default)]
pub struct Arbiter {
    pub learned: Learned,
    /// Apple's framework has listed all that it had at the start. Before that nothing is missing from its list.
    pub all_listed: bool,
    /// Models with more controllers than are listed, and when they are ours.
    twins: Vec<((u16, u16), Duration)>,
    /// Models whose twins came to an end in this run: what the last run learned about them is used up.
    ended: Vec<(u16, u16)>,
    /// A link and the silent entry it replaces.
    silent: Vec<(u64, u64)>,
}

fn joy_con_sides(category: &str) -> u8 {
    if !category.contains("Joy-Con") || category.contains("Joy-Con 2") {
        return 0;
    }
    match category {
        c if c.contains("(L/R)") => 3,
        c if c.contains("(L)") => 1,
        c if c.contains("(R)") => 2,
        _ => 3,
    }
}

impl Seen {
    fn apples(&self) -> bool {
        matches!(self.model.0, 0x045e | 0x054c | 0x057e) && !self.simulated
    }
    fn joy_con(&self) -> bool {
        self.model.0 == PRO.0 && matches!(self.model.1, 0x2006 | 0x2007 | 0x200e)
    }
    fn switch_2(&self) -> bool {
        crate::proto::switch2::is(self.model.0, self.model.1)
    }
    pub fn always_ours(&self) -> bool {
        self.own || self.joy_con() || self.switch_2()
    }
    fn is(&self, listed: &Listed) -> bool {
        if self.model == PRO && !self.simulated {
            return listed.category == "Switch Pro Controller";
        }
        !self.name.is_empty() && listed.name == self.name
    }
    /// Whether two of this model may be told apart at all.
    fn can_be_twin(&self) -> bool {
        self.promised
            && !self.always_ours()
            && (self.model == PRO || !self.apples())
            && !self.composite
    }
    fn can_be_silent(&self) -> bool {
        !self.always_ours() && !self.composite && (self.simulated || self.model == PRO)
    }
    fn alive(&self, now: Duration) -> bool {
        self.heard
            .is_some_and(|at| self.model != PRO || now.saturating_sub(at) < ALIVE)
    }
}

/// Whether to listen to a controller that Apple's framework reads, to learn if it is alive or silent there.
pub fn listen(this: &Seen, all: &[Seen]) -> bool {
    let several = all.iter().filter(|o| o.model == this.model).count() > 1;
    this.can_be_silent() || this.can_be_twin() && several
}

impl Arbiter {
    pub fn decide(&mut self, now: Duration, seen: &[Seen], listed: &[Listed]) -> Verdict {
        let mut verdict = Verdict::default();
        let mut soon = |at: Duration| {
            let wait = at.saturating_sub(now).max(Duration::from_millis(10));
            verdict.again = Some(verdict.again.map_or(wait, |w: Duration| w.min(wait)));
        };

        // Identical ones.
        let mut models: Vec<(u16, u16)> = vec![];
        for s in seen.iter().filter(|s| s.can_be_twin()) {
            if !models.contains(&s.model) {
                models.push(s.model);
            }
        }
        self.twins.retain(|(m, _)| models.contains(m));
        for model in models {
            let of = || seen.iter().filter(|s| s.model == model && s.can_be_twin());
            let alive = of().filter(|s| s.alive(now)).count();
            let known = listed.iter().filter(|l| of().any(|s| s.is(l))).count();
            let at = self.twins.iter().position(|(m, _)| *m == model);
            match at {
                Some(at) if alive < 2 || alive <= known => {
                    self.twins.remove(at);
                    self.ended.push(model);
                }
                None if alive >= 2 && alive > known => self.twins.push((model, now + TWINS)),
                _ => {}
            }
            if alive >= 2 && alive <= known {
                // Apple's framework reads them all now.
                of().for_each(|s| _ = self.learned.twins.remove(&s.link));
            }
            let again = self.all_listed
                && !self.ended.contains(&model)
                && of()
                    .filter(|s| s.alive(now))
                    .all(|s| self.learned.twins.contains(&s.link));
            if again && let Some((_, due)) = self.twins.iter_mut().find(|(m, _)| *m == model) {
                *due = now.min(*due);
            }
        }
        for (_, due) in &self.twins {
            if now < *due {
                soon(*due);
            }
        }
        let twin = |s: &Seen| {
            let mut due = self.twins.iter().filter(|(m, _)| *m == s.model);
            s.can_be_twin() && s.alive(now) && due.any(|(_, due)| now >= *due)
        };

        // Silent ones. Only when there is one of each, so that nobody else's entry is taken for theirs.
        self.silent.retain(|(link, id)| {
            seen.iter().any(|s| s.link == *link) && listed.iter().any(|l| l.id == *id)
        });
        for s in seen.iter().filter(|s| s.can_be_silent()) {
            let Some(pressed) = s.pressed else { continue };
            let mut same = listed.iter().filter(|l| s.is(l));
            let (Some(entry), None) = (same.next(), same.next()) else {
                continue;
            };
            let alone = seen
                .iter()
                .filter(|o| o.model == s.model && o.name == s.name)
                .count()
                == 1;
            if entry.moved || !alone || self.silent.iter().any(|(link, _)| *link == s.link) {
                continue;
            }
            if now >= pressed + SILENT {
                self.silent.push((s.link, entry.id));
            } else {
                soon(pressed + SILENT);
            }
        }

        for s in seen {
            let silent = self.silent.iter().any(|(link, _)| *link == s.link);
            if twin(s) {
                self.learned.twins.insert(s.link);
            }
            let ours = s.always_ours() || silent || twin(s) || {
                let there = listed.iter().any(|l| s.is(l));
                let known = self.all_listed && self.learned.late.contains(&s.link);
                let waited = known || now >= s.came + PROMISED;
                if there {
                    self.learned.late.remove(&s.link);
                } else if s.promised && !s.apples() {
                    if waited {
                        self.learned.late.insert(s.link);
                    } else {
                        soon(s.came + PROMISED);
                    }
                }
                !there && !s.apples() && (!s.promised || waited)
            };
            if ours {
                verdict.ours.push(s.link);
            }
        }
        let reported = |s: &&Seen| s.heard.is_some();
        for l in listed {
            let sides = joy_con_sides(&l.category);
            let unread = self.silent.iter().any(|(_, id)| *id == l.id)
                || seen.iter().any(|s| twin(s) && s.is(l))
                || seen.iter().filter(reported).any(|s| {
                    s.sides & sides != 0
                        || s.switch_2()
                            && l.category.contains("Switch 2") | l.category.contains("Joy-Con 2")
                });
            if unread {
                verdict.unread.push(l.id);
            }
        }
        verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn seen(link: u64, model: (u16, u16), name: &str) -> Seen {
        Seen {
            link,
            model,
            name: name.into(),
            promised: true,
            ..Seen::default()
        }
    }
    fn listed(id: u64, category: &str, name: &str) -> Listed {
        Listed {
            id,
            category: category.into(),
            name: name.into(),
            ..Listed::default()
        }
    }
    fn ours(v: &Verdict) -> &[u64] {
        &v.ours
    }

    /// However the two lists look, each physical controller is read exactly once.
    #[test]
    fn nobody_is_counted_twice() {
        let xbox = seen(1, (0x45e, 0xb13), "Xbox Wireless Controller");
        let sony = seen(2, (0x54c, 0xce6), "DualSense Wireless Controller");
        let mut a = Arbiter::default();
        let all = [
            listed(10, "Xbox One", "Xbox Wireless Controller"),
            listed(11, "DualSense", "DualSense Wireless Controller"),
        ];
        for t in [0, 100, 60_000] {
            // Also before Apple lists them: they are never ours.
            assert_eq!(a.decide(ms(t), &[xbox.clone(), sony.clone()], &[]).ours, []);
            assert_eq!(
                a.decide(ms(t), &[xbox.clone(), sony.clone()], &all),
                Verdict::default()
            );
        }
    }

    #[test]
    fn a_promised_controller_that_never_comes_is_ours_until_it_does() {
        let mut a = Arbiter::default();
        let pad = [seen(1, (0x2dc8, 0x301b), "8BitDo Ultimate 2C")];
        let v = a.decide(ms(0), &pad, &[]);
        assert_eq!((ours(&v), v.again), (&[][..], Some(PROMISED)));
        assert_eq!(a.decide(ms(2000), &pad, &[]).ours, [1]);
        // It is listed after all: it goes back, and is still read once.
        let v = a.decide(ms(9000), &pad, &[listed(7, "HID", "8BitDo Ultimate 2C")]);
        assert_eq!((v.ours, v.unread), (vec![], vec![]));
        let stranger = Seen {
            promised: false,
            ..pad[0].clone()
        };
        assert_eq!(a.decide(ms(0), &[stranger], &[]).ours, [1]);
    }

    fn pros(now: u64) -> [Seen; 2] {
        [1, 2].map(|link| Seen {
            heard: Some(ms(now)),
            ..seen(link, PRO, "Pro Controller")
        })
    }

    #[test]
    fn identical_controllers_that_are_listed_as_one_are_all_ours() {
        let mut a = Arbiter::default();
        let one = [listed(10, "Switch Pro Controller", "Pro Controller")];
        let two = [
            one[0].clone(),
            listed(11, "Switch Pro Controller", "Pro Controller"),
        ];
        assert_eq!(a.decide(ms(0), &pros(0), &one).ours, []);
        assert_eq!(a.decide(ms(2900), &pros(2900), &one).ours, []);
        let v = a.decide(ms(3000), &pros(3000), &one);
        assert_eq!((v.ours, v.unread), (vec![1, 2], vec![10]));
        let v = a.decide(ms(4000), &pros(4000), &two);
        assert_eq!((v.ours, v.unread), (vec![], vec![]));
        // One of them is only an entry that macOS forgot to remove.
        let mut dead = pros(9000);
        dead[1].heard = Some(ms(5000));
        a.decide(ms(9000), &dead, &one);
        dead[0].heard = Some(ms(20_000));
        assert_eq!(a.decide(ms(20_000), &dead, &one).ours, []);
        // An Xbox controller is never told apart this way.
        let x = [1, 2].map(|l| Seen {
            heard: Some(ms(1)),
            ..seen(l, (0x45e, 0xb13), "Xbox")
        });
        a.decide(ms(1), &x, &[]);
        assert_eq!(a.decide(ms(90_000), &x, &[]).ours, []);
    }

    /// The next run in the same program, as the lobby has one after each match.
    fn next_run(last: Arbiter) -> Arbiter {
        Arbiter {
            learned: last.learned,
            ..Arbiter::default()
        }
    }

    #[test]
    fn a_controller_that_was_waited_for_once_is_ours_at_once_the_next_time() {
        let mut a = Arbiter::default();
        let pad = [seen(1, (0x2dc8, 0x301b), "8BitDo Ultimate 2C")];
        let entry = [listed(7, "HID", "8BitDo Ultimate 2C")];
        a.decide(ms(0), &pad, &[]);
        assert_eq!(a.learned, Learned::NOTHING);
        assert_eq!(a.decide(ms(2000), &pad, &[]).ours, [1]);
        let mut a = next_run(a);
        // Not before Apple's list is whole: it may be on it this time.
        assert_eq!(a.decide(ms(0), &pad, &[]).ours, []);
        a.all_listed = true;
        assert_eq!(a.decide(ms(5), &pad, &[]).ours, [1]);
        // Another one of the same make is waited for.
        let other = [Seen {
            link: 2,
            ..pad[0].clone()
        }];
        assert_eq!(a.decide(ms(5), &other, &[]).ours, []);
        // Listed after all: it goes back at once, and next time it is waited for again.
        assert_eq!(a.decide(ms(900), &pad, &entry).ours, []);
        let mut a = next_run(a);
        a.all_listed = true;
        assert_eq!(a.decide(ms(0), &pad, &entry).ours, []);
        assert_eq!(a.decide(ms(1), &pad, &[]).ours, []);
    }

    #[test]
    fn twins_that_were_waited_for_once_are_ours_as_soon_as_both_speak() {
        let one = [listed(10, "Switch Pro Controller", "Pro Controller")];
        let two = [
            one[0].clone(),
            listed(11, "Switch Pro Controller", "Pro Controller"),
        ];
        let learned = || {
            let mut a = Arbiter::default();
            a.decide(ms(0), &pros(0), &one);
            assert_eq!(a.decide(ms(3000), &pros(3000), &one).ours, [1, 2]);
            let mut a = next_run(a);
            assert_eq!(a.decide(ms(0), &pros(0), &one).ours, []);
            a.all_listed = true;
            a
        };
        let mut a = learned();
        // An entry that macOS forgot to remove says nothing, and one alone stays Apple's.
        let mut dead = pros(10);
        dead[1].heard = None;
        assert_eq!(a.decide(ms(10), &dead, &one).ours, []);
        let mut a = learned();
        let v = a.decide(ms(10), &pros(10), &one);
        assert_eq!((v.ours, v.unread), (vec![1, 2], vec![10]));
        // If one falls silent for a moment, the usual time begins anew.
        a.decide(ms(5000), &dead, &one);
        assert_eq!(a.decide(ms(5010), &pros(5010), &one).ours, []);
        assert_eq!(a.decide(ms(8010), &pros(8010), &one).ours, [1, 2]);
        // A new one of the same make makes it all uncertain again.
        let mut a = learned();
        let mut three = pros(10).to_vec();
        three.push(Seen {
            link: 3,
            ..three[0].clone()
        });
        assert_eq!(a.decide(ms(10), &three, &two).ours, []);
        // Listed as two: they are Apple's, and what was learned is over.
        let mut a = learned();
        assert_eq!(a.decide(ms(10), &pros(10), &two).ours, []);
        assert_eq!(a.learned, Learned::NOTHING);
    }

    #[test]
    fn a_listed_controller_that_stays_silent_is_replaced() {
        let mut a = Arbiter::default();
        let mut pad = [seen(1, PRO, "Pro Controller")];
        let mut entry = [listed(10, "Switch Pro Controller", "Pro Controller")];
        assert!(listen(&pad[0], &pad));
        pad[0].pressed = Some(ms(1000));
        let v = a.decide(ms(1000), &pad, &entry);
        assert_eq!((ours(&v), v.again), (&[][..], Some(SILENT)));
        let v = a.decide(ms(1200), &pad, &entry);
        assert_eq!((v.ours, v.unread), (vec![1], vec![10]));
        // It stays so while that entry is there.
        pad[0].pressed = None;
        assert_eq!(a.decide(ms(9000), &pad, &entry).ours, [1]);
        assert_eq!(a.decide(ms(9001), &pad, &[]).ours, []);
        // One that works is left alone.
        entry[0].moved = true;
        pad[0].pressed = Some(ms(10_000));
        assert_eq!(a.decide(ms(20_000), &pad, &entry), Verdict::default());
    }

    #[test]
    fn joy_cons_and_switch_2_controllers_are_ours_and_apples_view_of_them_is_left() {
        let mut a = Arbiter::default();
        let entries = [
            listed(10, "Nintendo Switch Joy-Con (L/R)", "Joy-Con (L/R)"),
            listed(11, "Nintendo Switch Joy-Con (R)", "Joy-Con (R)"),
            listed(12, "Xbox One", "Xbox"),
        ];
        let mut left = Seen {
            sides: 1,
            ..seen(1, (0x57e, 0x2006), "Joy-Con (L)")
        };
        let v = a.decide(ms(0), &[left.clone()], &entries);
        assert_eq!((v.ours, v.unread), (vec![1], vec![])); // not before it has said something
        left.heard = Some(ms(1));
        assert_eq!(a.decide(ms(1), &[left], &entries).unread, [10]);
        let two = Seen {
            heard: Some(ms(1)),
            ..seen(3, (0x57e, 0x2069), "Pro Controller 2")
        };
        let v = a.decide(
            ms(2),
            &[two],
            &[listed(13, "Nintendo Switch 2 Pro Controller", "x")],
        );
        assert_eq!((v.ours, v.unread), (vec![3], vec![13]));
        let steam = Seen {
            own: true,
            ..seen(4, (0x28de, 0x1102), "Steam Controller")
        };
        assert_eq!(a.decide(ms(3), &[steam], &entries).ours, [4]);
    }

    #[test]
    fn what_macos_would_ask_permission_for_is_not_listened_to() {
        let pad = seen(1, (0x2dc8, 1), "8BitDo");
        let both = [
            pad.clone(),
            Seen {
                link: 2,
                ..pad.clone()
            },
        ];
        assert!(listen(&pad, &both) && !listen(&pad, &both[..1]));
        let keyboard = Seen {
            composite: true,
            ..pad
        };
        assert!(!listen(&keyboard, &both));
    }
}
