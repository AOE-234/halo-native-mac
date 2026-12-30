//! Connecting a controller, step by step. The words are hn-input's guide, the look is the rest of the menu's.
use super::{draw::*, native::*};
use crate::Zone;
use hn_input::pairing::{Guide, Method, Stage, headline};

impl Canvas<'_> {
    pub(super) fn connect(&mut self) {
        let room = self.room;
        let c = &room.connecting;
        let (title, note) = match c.guide.stage() {
            Stage::Found { kind, .. } | Stage::Joined { kind, .. } if kind.is_sideways() => (
                "Halo needs both Joy-Cons".into(),
                "Use left and right together.".into(),
            ),
            Stage::Found { kind, .. } => (
                format!("{} connected", kind.name()),
                "Press a button to join".into(),
            ),
            Stage::Joined { kind, player, .. } => {
                let joined = room
                    .party
                    .seats
                    .iter()
                    .any(|s| s.online && s.device.place == *player);
                (
                    format!("{} connected", kind.name()),
                    if joined {
                        "Ready to play"
                    } else {
                        "Press a button to join"
                    }
                    .into(),
                )
            }
            Stage::Full { .. } => ("4 players max".into(), "Leave a seat to swap in.".into()),
            Stage::Connect { method, .. } => {
                (c.guide.guide_of(*method).title.into(), headline(&c.there))
            }
            Stage::Closed | Stage::Choose => ("Connect a controller".into(), headline(&c.there)),
        };
        self.top(&title, &note);
        let chosen = room.guide_method();
        let guide = c
            .guide
            .guide_of(chosen.unwrap_or(Method::ALL[room.cursor.min(5)]));
        let status = c.status(room.now);
        self.describe(
            r(LEFT, 30, WIDE, 110),
            format!(
                "Connect a controller. {}. {}: {}",
                status.trim_end_matches('.'),
                guide.tab,
                guide.brief
            ),
        );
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
            Some(guide) if guide.method == Method::Xbox => self.connect_xbox(guide),
            Some(guide) => self.connect_steps(guide),
            None => self.connect_kinds(),
        }
        self.connect_status();
        self.hints(&[
            (Press::Yes, "Return", "Select"),
            (Press::Shoulders, "", "Kind"),
            (Press::Back, "Esc", "Back"),
        ]);
    }

    /// Every kind in one line, so that nobody has to press anything to know what to hold.
    fn connect_kinds(&mut self) {
        let c = &self.room.connecting;
        if !matches!(c.guide.stage(), Stage::Choose | Stage::Closed) {
            if c.welcoming() {
                let area = r(LEFT, 435, WIDE, 72);
                label("Returning to lobby…", area, heading(42).center(), GOLD);
                self.describe(area, "Returning to lobby…");
            }
            return;
        }
        let (title, text) = (
            "Used before? Turn on or plug in.",
            "New controller? Pick its kind above.",
        );
        let head = r(LEFT, 236, WIDE, 96);
        label(title, r(LEFT, 236, WIDE, 52), heading(40), GOLD);
        label(text, r(LEFT, 288, WIDE, 40), small(26), TEXT);
        self.describe(head, format!("{title} {text}"));

        for (i, method) in Method::ALL.into_iter().enumerate() {
            let guide = c.guide.guide_of(method);
            let row = r(LEFT, 344. + i as f64 * 68., WIDE, 60);
            panel(row, 7.);
            let name = r(row.x + 22., row.y, 200, row.height);
            label(guide.tab, name, bright(26).min(22), AQUA);
            let words = r(row.x + 236., row.y, row.width - 256., row.height);
            label(guide.brief, words, small(29).min(22), TEXT);
            self.describe(row, format!("{}. {}", guide.tab, guide.brief));
        }
    }

    /// Below the steps, on every page of the guide: what is going on and what can be chosen.
    fn connect_status(&mut self) {
        let room = self.room;
        let callers = room.connecting.callers(room.now);
        let words = room.connecting.status(room.now);
        if self.room.guide_method() == Some(Method::Xbox)
            && (words == hn_input::words::XBOX_SEARCH || words == hn_input::words::XBOX_ASK)
        {
            return;
        }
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
        let color = if words == hn_input::words::XBOX_SEARCH {
            SECONDARY
        } else if good {
            GOLD
        } else {
            ALERT
        };
        label(words, area, small(24).multi().min(22), color);
    }

    fn connect_xbox(&mut self, guide: &Guide) {
        let [start, hold, release] = &guide.steps;
        let area = r(LEFT, 240, 860, 180);
        panel(area, 14.);
        let (cx, cy) = (180., area.mid_y());
        self.image("xbox", r(cx - 95., cy - 64., 190, 128), true);
        for (size, part) in [(50., 0.3), (36., 0.6), (22., 1.)] {
            dot(cx, cy - 35., size, GOLD.alpha(part))
        }
        label(
            start.short.join(" "),
            r(310, area.y, 580, area.height),
            heading(38).min(26),
            TEXT,
        );

        self.describe(area, start.text);

        let area = r(LEFT, 436, 860, 312);
        panel(area, 14.);
        label(
            hold.short.join(" "),
            r(80, 452, 796, 56),
            heading(40).min(28),
            TEXT,
        );
        self.image("xbox_top", r(142, 518, 672, 201), true);
        circle(r(401, 636, 50, 50), GOLD, 4.);
        self.describe(area, hold.text);
        let late = self.room.connecting.waits(self.room.now) == Some(true);
        let on = self.room.connecting.bluetooth == hn_input::pairing::Bluetooth::On;
        let state = if !on {
            return;
        } else if late {
            hn_input::words::FAILED
        } else if self.room.connecting.xbox_step() == Some(crate::XboxStep::Asking) {
            hn_input::words::XBOX_ASK
        } else if self.room.connecting.xbox_step() == Some(crate::XboxStep::Connecting) {
            hn_input::words::CONNECTING
        } else {
            hn_input::words::XBOX_SEARCH
        };
        let card = r(932, 240, 556, 508);
        panel(card, 14.);
        self.art
            .paint_image("xbox", r(1040, 336, 340, 216), true, 0.6, 0.5);
        label(
            release.short.join(" "),
            r(954, 258, 512, 60),
            heading(38).center(),
            TEXT,
        );
        self.describe(card, release.text);
        let title = r(954, 553, 512, 60);
        label(
            state,
            title,
            heading(42).center().min(28),
            if late { ALERT } else { TEXT },
        );
        self.describe(title, state);
        if late {
            self.control("Try again", r(1006, 638, 408, 68), Zone::RetryXbox, None);
        } else if self.room.connecting.xbox_step() == Some(crate::XboxStep::Asking) {
            mac_click(r(1166, 632, 88, 72));
        } else if state == hn_input::words::XBOX_SEARCH {
            label(
                hn_input::words::XBOX_JOIN,
                r(954, 635, 512, 52),
                bright(29).center(),
                SECONDARY,
            );
        }
    }

    fn connect_steps(&mut self, guide: &Guide) {
        for (i, step) in guide.steps.iter().enumerate() {
            let rect = r(LEFT + i as f64 * 486., 260, 468, 240);
            panel(rect, 12.);
            self.describe(rect, format!("Step {}. {}", i + 1, step.text));
            dot(rect.x + 50., rect.y + 111., 62., GOLD);
            label(
                (i + 1).to_string(),
                r(rect.x + 19., rect.y + 79., 62, 64),
                heading(38).center(),
                INK,
            );
            let [first, second] = step.short;
            label(
                first,
                r(rect.x + 98., rect.y + 62., 358, 54),
                heading(38).min(24),
                TEXT,
            );
            label(
                second,
                r(rect.x + 98., rect.y + 116., 358, 48),
                bright(30).min(22),
                BLUE,
            );
        }
        for (i, (name, text)) in guide.notes.iter().enumerate() {
            let y = 540. + i as f64 * 70.;
            let rect = r(LEFT, y, 960, 62);
            self.describe(rect, format!("{name}. {text}"));
            label(*name, r(LEFT, y, 300, 34), bold(27).min(22), GOLD);
            label(
                *text,
                r(LEFT + 316., y, 644, 64),
                small(27).multi(),
                SECONDARY,
            );
        }
    }
}
