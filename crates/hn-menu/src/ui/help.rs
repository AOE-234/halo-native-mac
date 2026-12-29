//! How to play. Connecting a controller has a page of its own (`connect.rs`).
use super::{draw::*, native::*, panels::stick_axes};
use crate::{Objective, PadLabels, Zone};
use hn_input::Control;

impl Canvas<'_> {
    pub(super) fn guide(&mut self) {
        let room = self.room;
        let p = &room.plan;
        let pad = room.guide_pad();
        let count = room.party.seats.len();
        let current = room.seat.min(3);
        let color = if count > 0 { SEATS[current] } else { AQUA };
        let missing = room.party.missing();
        self.top(
            "How to play",
            if room.in_game {
                "What every button does, and what this match is about."
            } else {
                "The same buttons do the same in every Halo here."
            },
        );
        // The controller in hand, with what it does.
        let card = r(LEFT, 156, 900, 560);
        panel(card, 12.);
        let device = pad
            .map(PadLabels::short_name)
            .unwrap_or_else(|| "Any controller".into());
        let title = match split_place(count, current) {
            Some(place) => format!("Player {}  ·  {device}  ·  {place}", current + 1),
            None => device,
        };
        let area = r(card.x + 30., card.y + 16., 840, 52);
        label(&title, area, heading(36).min(24), color.light());
        self.describe(area, title);

        let axes = pad.map_or([0.; 6], |d| stick_axes(&d.pad));
        let style = &p.options.pads[current];
        for i in 0..2 {
            let (x, y) = (card.x + 140. + i as f64 * 230., card.y + 176.);
            let (dx, dy) = (axes[2 * i] as f64, axes[2 * i + 1] as f64);
            circle(r(x - 74., y - 74., 148, 148), SECONDARY.alpha(0.6), 2.5);
            dot(x + dx * 46., y - dy * 46., 64., color.alpha(0.3));
            dot(x + dx * 46., y - dy * 46., 52., color);
            let action = if (i == 0) != style.swap_sticks {
                "Move"
            } else {
                "Look"
            };
            let which = if i == 0 { "Left stick" } else { "Right stick" };
            label(
                action,
                r(x - 110., y + 84., 220, 44),
                heading(34).center(),
                TEXT,
            );
            label(
                which,
                r(x - 110., y + 126., 220, 32),
                small(22).center(),
                SECONDARY,
            );
            self.describe(
                r(x - 110., y - 74., 220, 232),
                format!("{which}: {action}."),
            );
        }
        let trigger = match style.swap_shoulders {
            false => Control::LeftTrigger,
            true => Control::LeftShoulder,
        };
        // What the controller has not got is not named. For some of it there is another way.
        let name = |button: Control, usual: &str| match pad {
            None => Some(usual.to_owned()),
            Some(d) => {
                let own = d.printed(button).map(str::to_owned);
                own.or_else(|| d.stand_in(button, trigger))
            }
        };
        let (fire, throw) = match style.swap_shoulders {
            false => (name(Control::RightTrigger, "RT"), name(trigger, "LT")),
            true => (name(Control::RightShoulder, "RB"), name(trigger, "LB")),
        };
        let click = name(Control::RightStick, "RS");
        let (scope, grenade) = match style.classic_scope {
            false => (throw, click),
            true => (click, throw),
        };
        let jump = match pad.and_then(|d| d.kind().glyph(Control::South)) {
            Some(glyph) if glyph.spoken != "the bottom button" => glyph.label,
            Some(_) => "Bottom",
            None => "A",
        };
        let menu = pad.map_or("Menu", PadLabels::menu_name);
        let keys = [
            (fire, "Fire"),
            (scope, "Scope"),
            (grenade, "Grenade"),
            (Some(jump.into()), "Jump"),
            (Some(menu.into()), "The match menu"),
        ];
        let keys = keys.into_iter().filter_map(|(b, what)| Some((b?, what)));
        for (i, (button, what)) in keys.enumerate() {
            let y = card.y + 116. + i as f64 * 56.;
            button_sign(&button, card.x + 510., y, None);
            let area = r(card.x + 636., y - 22., 250, 44);
            label(what, area, bright(27).min(22), TEXT);
            self.describe(area, format!("{button}: {what}."));
        }
        line(card.x + 30., card.y + 400., 840.);
        let tip = match room.mission_tip() {
            Some(tip) => tip.to_owned(),
            None => format!(
                "{} {}",
                room.scope_tip(),
                "Every player can change this in their controls."
            ),
        };
        let area = r(card.x + 30., card.y + 416., 840, 130);
        label(&tip, area, small(25).multi(), SECONDARY);
        self.describe(area, tip);

        let steps: [(&str, String); 3] = if room.in_game {
            [
                ("Goal", p.objective().into()),
                (
                    "Pause",
                    "Any player can stop the match for everybody.".into(),
                ),
                (
                    "A controller stopped?",
                    "Turn it on again, or press A or × on another one. The match waits.".into(),
                ),
            ]
        } else {
            let join = pad.map_or("A or ×", PadLabels::confirm_name);
            [
                (
                    "1. Everybody needs a controller",
                    "A cable always works. The button below shows the way without one.".into(),
                ),
                (
                    "2. Join",
                    match missing {
                        Some(i) => format!("Turn on Player {}’s controller again.", i + 1),
                        None => format!("Each presses {join}. The first is player 1."),
                    },
                ),
                (
                    "3. Play",
                    "Pick a map and start. Alone, play a campaign or explore.".into(),
                ),
            ]
        };
        for (i, (title, text)) in steps.into_iter().enumerate() {
            let card = r(972, 156. + i as f64 * 190., 516, 180);
            panel(card, 12.);
            label(
                title,
                r(card.x + 24., card.y + 12., 470, 46),
                heading(30).min(24),
                GOLD,
            );
            label(
                &text,
                r(card.x + 24., card.y + 62., 470, 112),
                small(24).multi(),
                TEXT,
            );
            self.describe(card, format!("{title}. {text}"));
        }
        let actions = room.actions();
        let width = 390.;
        for (i, zone) in actions.into_iter().enumerate() {
            let name = match zone {
                Zone::Resume => "Resume",
                Zone::Connect => "Connect a controller",
                Zone::Controls => "Controllers",
                _ if room.in_game => "Back to the menu",
                _ => "Back to the lobby",
            };
            let rect = r(LEFT + i as f64 * (width + 16.), 738, width, 70);
            self.control(name, rect, zone, None);
        }
        self.hints(&[
            (Press::Yes, "Return", "Select"),
            (Press::Shoulders, "", "Player"),
            (Press::Back, "Esc", "Back"),
        ]);
    }
}
