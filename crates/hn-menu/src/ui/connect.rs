//! Connecting a controller, step by step. The words are hn-input's guide, the look is the rest of the menu's.
use super::{draw::*, native::*};
use crate::{Zone, connect::how_to_join};
use hn_input::pairing::{Guide, Method, Stage, headline};

impl Canvas<'_> {
    pub(super) fn connect(&mut self) {
        let room = self.room;
        let c = &room.connecting;
        let (title, note) = match c.guide.stage() {
            Stage::Found { kind, .. } => (
                "Found it".to_owned(),
                format!("{}. {}", kind.name(), how_to_join(*kind)),
            ),
            Stage::Joined { kind, player, .. } => {
                let joined = room.party.seats.iter().any(|s| s.device.place == *player);
                if joined {
                    (format!("Player {} is in", player + 1), kind.name().into())
                } else {
                    ("It works".into(), how_to_join(*kind))
                }
            }
            Stage::Full { kind, .. } => (
                "Four players are in already".into(),
                format!("{}. It can join when somebody leaves.", kind.name()),
            ),
            Stage::Connect { method, .. } => {
                (c.guide.guide_of(*method).title.into(), headline(&c.there))
            }
            Stage::Closed | Stage::Choose => ("Connect a controller".into(), headline(&c.there)),
        };
        self.top(&title, &note);
        let chosen = room.guide_method();
        for (i, method) in Method::ALL.into_iter().enumerate() {
            let rect = r(LEFT + i as f64 * 242., 156, 230, 60);
            let zone = Zone::Method(i);
            let name = c.guide.guide_of(method).tab;
            let ink = self.ground(rect, zone, 7.);
            let on = chosen == Some(method);
            if on && !self.is_hot(zone) {
                stroke(rect, GOLD, 7., 2.);
            }
            let color = if on && !self.is_hot(zone) { GOLD } else { ink };
            label(
                name,
                rect.inset_by(8., 0.),
                bright(26).center().min(22),
                color,
            );
            self.zone(rect, zone, name);
        }
        match c.guide.guide() {
            Some(guide) => self.connect_steps(guide),
            None => self.connect_kinds(),
        }
        self.connect_status();
        let known = r(1040, 696, 448, 56);
        self.control("Known controllers", known, Zone::KnownPads, None);
        self.hints(&[
            (Press::Yes, "Return", "Pick"),
            (Press::Shoulders, "", "Kind"),
            (Press::Back, "Esc", "Back"),
        ]);
    }

    /// Every kind in one line, so that nobody has to press anything to know what to hold.
    fn connect_kinds(&mut self) {
        let c = &self.room.connecting;
        let greets = !matches!(c.guide.stage(), Stage::Closed | Stage::Choose);
        let (title, text) = match greets {
            false => (
                "Used here before? Press its button.",
                "It reconnects by itself: press the Xbox or PS button, or any button on the others. New controller:",
            ),
            true => (
                "One moment",
                "Then this page goes on, for the next controller.",
            ),
        };
        let head = r(LEFT, 236, WIDE, 96);
        label(title, r(LEFT, 236, WIDE, 52), heading(40), GOLD);
        label(text, r(LEFT, 288, WIDE, 40), small(26), TEXT);
        self.describe(head, format!("{title} {text}"));
        if greets {
            return;
        }
        for (i, method) in Method::ALL.into_iter().enumerate() {
            let guide = c.guide.guide_of(method);
            let row = r(LEFT, 340. + i as f64 * 58., WIDE, 52);
            panel(row, 7.);
            let name = r(row.x + 22., row.y, 200, row.height);
            label(guide.tab, name, bright(26).min(22), AQUA);
            let words = r(row.x + 236., row.y, row.width - 256., row.height);
            label(guide.brief, words, small(25).min(22), TEXT);
            self.describe(row, format!("{}. {}", guide.tab, guide.brief));
        }
    }

    /// Below the steps, on every page of the guide: what is going on, what can be chosen, and the known controllers.
    fn connect_status(&mut self) {
        let room = self.room;
        let callers = room.connecting.callers(room.now);
        let words = room.connecting.status(room.now);
        let mut right = LEFT + WIDE + 10.;
        for (spot, kind) in callers.iter().rev() {
            right -= 300.;
            let again = room.connecting.finder.failed().is_some() && callers.len() == 1;
            let name = if again { "Try again" } else { kind.name() };
            self.control(name, r(right, 762, 290, 58), Zone::Caller(*spot), None);
        }
        if words.is_empty() {
            return;
        }
        let area = r(LEFT, 758, right - LEFT - 14., 66);
        self.describe(area, &*words);
        let good = room.connecting.is_getting_on(room.now);
        let color = if good { GOLD } else { ALERT };
        label(words, area, small(24).multi().min(22), color);
    }

    fn connect_steps(&mut self, guide: &Guide) {
        for (i, step) in guide.steps.iter().enumerate() {
            let rect = r(LEFT + i as f64 * 486., 240, 468, 306);
            panel(rect, 12.);
            self.describe(rect, format!("Step {}. {}", i + 1, step.text));
            dot(rect.x + 50., rect.y + 52., 62., GOLD);
            label(
                (i + 1).to_string(),
                r(rect.x + 19., rect.y + 20., 62, 64),
                heading(38).center(),
                INK,
            );
            let [first, second] = step.short;
            label(
                first,
                r(rect.x + 98., rect.y + 14., 358, 44),
                heading(31).min(23),
                TEXT,
            );
            label(
                second,
                r(rect.x + 98., rect.y + 56., 358, 36),
                bright(24).min(22),
                BLUE,
            );
            label(
                step.text,
                r(rect.x + 24., rect.y + 106., 424, 194),
                small(23).multi(),
                SECONDARY,
            );
        }
        for (i, (name, text)) in guide.notes.iter().enumerate() {
            let y = 566. + i as f64 * 64.;
            let rect = r(LEFT, y, 960, 62);
            self.describe(rect, format!("{name}. {text}"));
            label(*name, r(LEFT, y, 300, 34), bold(23).min(22), GOLD);
            label(
                *text,
                r(LEFT + 316., y, 644, 64),
                small(23).multi(),
                SECONDARY,
            );
        }
        if self.room.connecting.offers_settings(self.room.now) {
            let words = "This step needs a mouse. The button below opens Bluetooth settings.";
            let area = r(1040, 562, 448, 64);
            label(words, area, small(23).multi(), TEXT);
            self.describe(area, words);
            let rect = r(1040, 632, 448, 56);
            let name = "Open Bluetooth settings";
            self.control(name, rect, Zone::BluetoothSettings, None);
        }
    }
}
