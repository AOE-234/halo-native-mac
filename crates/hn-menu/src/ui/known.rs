//! The controllers that were here before: connected or not, how full, and what brings each one back.
use super::{draw::*, native::*};
use crate::{KnownPad, Whereabouts, Zone, connect::how_to_join, room::PAGE};
use hn_input::pairing::wake;

const LINES: usize = PAGE as usize;

/// Where it is, in a word or two, and what to do with it.
fn words(pad: &KnownPad, seats: usize) -> (String, String) {
    match pad.place {
        Whereabouts::Player(n) if n < seats => (format!("Player {}", n + 1), String::new()),
        Whereabouts::Player(_) | Whereabouts::Waiting => {
            ("Connected".into(), how_to_join(pad.kind))
        }
        Whereabouts::OnTheMac => ("Connected".into(), "Press any button on it.".into()),
        Whereabouts::Away => ("Not connected".into(), wake(pad.kind).into()),
    }
}

impl Canvas<'_> {
    pub(super) fn known(&mut self) {
        let room = self.room;
        let all = room.connecting.known();
        self.top(
            "Known controllers",
            "They reconnect by themselves when you press their button.",
        );
        if all.is_empty() {
            let line = "None yet. Controllers you connect will show up here.";
            let area = r(LEFT, 340, WIDE, 50);
            label(line, area, bright(28).center(), SECONDARY);
            self.describe(area, line);
            let back = r(618, 430, 300, 68);
            self.control("Back", back, Zone::Close, None);
        }
        let index = room.cursor.min(all.len().saturating_sub(1));
        let first = index / LINES * LINES;
        for (i, pad) in all.iter().enumerate().skip(first).take(LINES) {
            let rect = r(LEFT, 158. + (i - first) as f64 * 72., WIDE, 62);
            let zone = Zone::KnownPad(i);
            let ink = self.ground(rect, zone, 7.);
            let quiet = if self.is_hot(zone) { INK } else { BLUE };
            let (place, todo) = words(pad, room.party.seats.len());
            let battery = pad.battery.map_or(String::new(), |b| match b.charging {
                true => format!("{}%, charging", b.percent),
                false => format!("{}%", b.percent),
            });
            let there = pad.place != Whereabouts::Away;
            let icon = r(rect.x + 22., rect.mid_y() - 14., 36, 28);
            symbol(
                if there {
                    "gamecontroller.fill"
                } else {
                    "gamecontroller"
                },
                icon,
                quiet,
            );
            for (x, width, text, style, color) in [
                (76., 430., pad.name.as_str(), heading(29).min(22), ink),
                (520., 230., place.as_str(), bright(25).min(22), quiet),
                (764., 220., battery.as_str(), bright(25).min(22), ink),
                (998., 420., todo.as_str(), small(24).min(22), ink),
            ] {
                let area = r(rect.x + x, rect.y, width, rect.height);
                label(text, area, style, color);
            }
            let spoken = [pad.name.as_str(), &place, &battery, &todo];
            let spoken: Vec<_> = spoken.into_iter().filter(|s| !s.is_empty()).collect();
            self.zone(rect, zone, spoken.join(". "));
        }
        let mut hints = vec![(Press::Yes, "Return", "Pick")];
        if all.is_empty() {
            hints.clear();
        }
        self.list_foot(hints, index, all.len());
    }
}
