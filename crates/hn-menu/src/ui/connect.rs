//! Connecting a controller, step by step. The words are hn-input's guide, the look is the rest of the menu's.
use super::{draw::*, native::*};
use crate::Zone;
use hn_input::pairing::{Bluetooth, Finish, Guide, Method, Stage, headline};

impl Canvas<'_> {
    pub(super) fn connect(&mut self) {
        let room = self.room;
        let c = &room.connecting;
        let (title, note) = match c.guide.stage() {
            Stage::Found { kind, .. } => (
                "Found it".to_owned(),
                format!("{}. Press A, Cross or Start on it to join.", kind.name()),
            ),
            Stage::Joined { kind, player, .. } => {
                let joined = room.party.seats.iter().any(|s| s.device.place == *player);
                if joined {
                    (format!("Player {} is in", player + 1), kind.name().into())
                } else {
                    ("It works".into(), "Press A on it to join.".into())
                }
            }
            Stage::Full { kind, .. } => (
                "Four players are in already".into(),
                format!("{}. It can join when somebody leaves.", kind.name()),
            ),
            Stage::Connect { method, .. } => (method.guide().title.into(), headline(&c.there)),
            Stage::Closed | Stage::Choose => ("Connect a controller".into(), headline(&c.there)),
        };
        self.top(&title, &note);
        let chosen = room.guide_method();
        for (i, method) in Method::ALL.into_iter().enumerate() {
            let rect = r(LEFT + i as f64 * 242., 156, 230, 60);
            let zone = Zone::Method(i);
            let name = method.guide().tab;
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
        match chosen {
            Some(method) => self.connect_steps(method.guide(), c.guide.hint(c.bluetooth)),
            None => {
                let (title, text) = match c.guide.stage() {
                    Stage::Closed | Stage::Choose => (
                        "The easy way: plug it in",
                        "Any controller works with a cable, and nobody needs the mouse. To play without one, pick its kind above. Those that were connected before come back when you turn them on.",
                    ),
                    _ => (
                        "One moment",
                        "Then the guide goes on, for the next controller.",
                    ),
                };
                let card = r(LEFT, 262, WIDE, 260);
                panel(card, 14.);
                symbol(
                    "cable.connector",
                    r(card.x + 50., card.y + 78., 110, 100),
                    AQUA,
                );
                label(
                    title,
                    r(card.x + 210., card.y + 36., 1180, 60),
                    heading(44),
                    GOLD,
                );
                let area = r(card.x + 210., card.y + 108., 1180, 130);
                label(text, area, small(28).multi(), TEXT);
                self.describe(card, format!("{title}. {text}"));
            }
        }
        self.hints(&[
            (Press::Yes, "Return", "Pick"),
            (Press::Shoulders, "", "Kind"),
            (Press::Back, "Esc", "Back"),
        ]);
    }

    fn connect_steps(&mut self, guide: &Guide, hint: Option<&str>) {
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
        let settings = guide.finish == Finish::BluetoothSettings;
        if settings {
            let words = "The last step needs the mouse. This page listens meanwhile and comes back by itself.";
            let area = r(1040, 566, 448, 96);
            label(words, area, small(23).multi(), TEXT);
            self.describe(area, words);
            let rect = r(1040, 676, 448, 64);
            self.control(
                "Open Bluetooth settings",
                rect,
                Zone::BluetoothSettings,
                None,
            );
        }
        if let Some(hint) = hint {
            let area = if settings {
                r(LEFT, 760, WIDE, 62)
            } else {
                r(1040, 566, 448, 240)
            };
            self.describe(area, hint);
            let asks = self.room.connecting.bluetooth == Bluetooth::Asking;
            label(
                hint,
                area,
                small(23).multi(),
                if asks { GOLD } else { ALERT },
            );
        }
    }
}
