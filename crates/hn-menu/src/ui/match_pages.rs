//! What is painted over a match: its menu, and the picture while it loads.
use super::{Rect, draw::*, lobby::mode_name, native::*};
use crate::{Zone, volume_words};

/// What the settings say about the volume.
pub(super) fn about_volume(sound: &str) -> String {
    let mut text = String::from("Game volume only; Mac volume stays separate. ");
    if !sound.is_empty() {
        text += &format!("Playing on: {sound}. ");
    }
    text + "You can also adjust it from Pause."
}

/// In place of a map's name.
const FILM: &str = "Saved film";

impl Canvas<'_> {
    pub(super) fn match_menu(&mut self) {
        let room = self.room;
        let owner = room.seat.min(3);
        let color = SEATS[owner];
        let items = room.menu_items();
        let (head, step, row_h) = if items.len() > 6 {
            (150., 72., 62.)
        } else {
            (158., 78., 67.)
        };
        let height = head + 12. + items.len() as f64 * step;
        let card = r(408, 70. + (690. - height) / 2., 720, height);
        // In the colour of whoever opened it.
        fill(card, rgb(0x061422).alpha(0.96), 16.);
        stroke(card, color, 16., 2.);
        fill(r(card.x, card.y, 8, card.height - 16.), color, 0.);
        let x = card.x + 40.;
        let wide = card.width - 80.;
        let missing = room.party.missing();
        let said = match missing {
            _ if room.away => "Halo is in the background".into(),
            Some(i) => format!("P{} disconnected", i + 1),
            None if room.party.seats.len() <= 1 => "Paused".into(),
            None => format!("Paused · P{}", owner + 1),
        };
        let ink = if room.away || missing.is_some() {
            GOLD
        } else {
            color.light()
        };
        label(
            &said,
            r(x, card.y + 22., wide, 32),
            bold(23).spaced(1.5).min(22),
            ink,
        );
        let name = if room.film {
            FILM
        } else {
            &room.plan.level().name
        };
        label(
            name,
            r(x, card.y + 54., wide, 54),
            heading(46).min(26),
            TEXT,
        );
        let mode = room.plan.match_name();
        let mode = if room.plan.mode().mode == 1 {
            mode_name(&room.plan)
        } else {
            mode
        };
        let players = room.party.seats.len();
        let s = if players == 1 { "" } else { "s" };
        let about = match room.film {
            true => format!("{players} player{s}"),
            false => format!("{mode}  ·  {players} player{s}"),
        };
        label(
            &about,
            r(x, card.y + 108., wide, 34),
            small(24).min(22),
            SECONDARY,
        );
        self.describe(
            r(x, card.y + 22., wide, 120),
            format!("{said}. {name}. {}.", about.replace("  ·  ", ", ")),
        );
        for (i, (name, zone)) in items.into_iter().enumerate() {
            let row = r(x, card.y + head + i as f64 * step, wide, row_h);
            match zone {
                Zone::Volume => self.volume(row),
                _ => self.line_item(row, zone, &name, "", None),
            }
        }
        let tip = match missing {
            _ if room.away => Some("Press any button to resume.".into()),
            Some(_) => Some("Turn back on, or swap controller.".into()),
            None => room.mission_tip().map(str::to_owned),
        };
        if let Some(tip) = tip {
            let style = bright(26).center().min(22);
            let w = (text_width(&tip, style) + 60.).min(WIDE);
            let area = r(768. - w / 2., 14, w, 50);
            fill(area, INK.alpha(0.94), 9.);
            stroke(area, GOLD.alpha(0.6), 9., 1.);
            label(&tip, area.inset_by(18., 0.), style, GOLD);
            self.describe(area, tip);
        }
        let mut hints = vec![(Press::Yes, "Return", "Select")];
        // Without somebody the match goes on only with the line that is held, or from the keyboard.
        if missing.is_none() || room.keys {
            hints.push((Press::Back, "Esc", "Resume"))
        }
        self.hints(&hints);
        if room.party.hold_fraction(room.now) > 0. {
            self.moves(self.frame)
        }
    }
    fn volume(&mut self, row: Rect) {
        let volume = self.room.plan.options.volume;
        let zone = Zone::Volume;
        let ink = self.ground(row, zone, 7.);
        let hot = self.is_hot(zone);
        label(
            "Volume",
            r(row.x + 22., row.y, 160, row.height),
            bright(27),
            ink,
        );
        self.zone(row, zone, format!("Volume  {}", volume_words(volume)));
        let right = r(row.max_x() - 306., row.y, 306, row.height);
        let track = r(right.x + 48., right.mid_y() - 6., 112, 12);
        let (ground, bar) = if hot {
            (INK.alpha(0.25), INK)
        } else {
            (LINE, BLUE)
        };
        fill(track, ground, 0.);
        let width = track.width * f64::from(volume.clamp(0, 100)) / 100.;
        fill(Rect { width, ..track }, bar, 0.);
        let words = r(right.x + 168., right.y, 92, right.height);
        label(
            volume_words(volume),
            words,
            bright(25).center().min(22),
            bar,
        );
        for (side, x) in [(-1, right.x), (1, right.max_x() - 48.)] {
            let arrow = r(x, right.y, 48, right.height);
            chevron(side, arrow, if hot { INK } else { SECONDARY });
            let name = if side < 0 { "Quieter" } else { "Louder" };
            self.zone(arrow, Zone::Louder(side), name);
        }
    }

    pub(super) fn loading(&mut self) {
        let room = self.room;
        let p = &room.plan;
        let f = self.frame;
        // Behind a film there is no map's picture.
        let picture = match room.film {
            true => "backdrop".into(),
            false => format!("loading-{}", p.key()),
        };
        self.art
            .paint_backdrop(&format!("loading {picture}"), f, || {
                fill(f, INK, 0.);
                self.image(&picture, f, false);
                gradient(f, INK.alpha(0.1), INK.alpha(0.75));
                // Under the writing.
                gradient(
                    r(f.x, f.y + f.height * 0.5, f.width, f.height * 0.5),
                    INK.alpha(0.),
                    INK.alpha(0.96),
                );
                gradient(
                    r(f.x, f.y, f.width, f.height * 0.26),
                    INK.alpha(0.64),
                    INK.alpha(0.),
                );
            });
        self.image("logo", r(LEFT, 40, 230, 56), true);
        let players = room.party.seats.len();
        if players > 1 && !room.stopping && !room.film {
            let area = r(1120, 40, 368, 207);
            self.screen_shares(area);
        }
        if let Some(tip) = room.mission_tip()
            && !room.stopping
        {
            let band = r(LEFT, 486, WIDE, 76);
            fill(band, INK.alpha(0.9), 12.);
            symbol("person.3.fill", r(72, 507, 53, 34), GOLD);
            label(tip, r(146, 486, 1320, 76), bright(26).min(22), TEXT);
            self.describe(band, tip);
        }
        eyebrow(&p.game().name, LEFT, 588., 840.);
        let name = if room.film { FILM } else { &p.level().name };
        label(name, r(LEFT, 620, WIDE, 84), heading(72).min(36), TEXT);
        let mode = if p.mode().mode == 1 {
            mode_name(p)
        } else {
            p.match_name()
        };
        let s = if players == 1 { "" } else { "s" };
        let (about, goal) = match room.film {
            true => ("P1 controls camera".into(), ""),
            false => (
                format!("{mode}  ·  {players} player{s}"),
                crate::Objective::objective(p),
            ),
        };
        label(&about, r(LEFT, 706, WIDE, 40), bright(27).min(22), BLUE);
        label(goal, r(LEFT, 748, WIDE, 36), small(24).min(22), SECONDARY);
        self.describe(r(LEFT, 588, WIDE, 196), format!("{name}. {about}. {goal}"));
        let track = r(LEFT, 806, WIDE, 6);
        fill(track, LINE, 0.);
        let cancel = room.cancel_fraction();
        if room.stopping {
            fill(track, GOLD, 0.)
        } else if !self.art.loading_bar {
            let phase = (1. + (room.now * 2.2).sin()) * 0.5;
            let width = 250.;
            let x = track.x + phase * (track.width - width);
            fill(Rect { x, width, ..track }, GOLD, 0.);
        }
        let line = r(LEFT, 826, WIDE, 48);
        label(&room.busy_text, line, bright(26), GOLD);
        if !room.stopping && (cancel > 0. || !room.keys) {
            let (sign, face) = self.sign_of(Press::Back, "");
            let words = if cancel > 0. {
                "Keep holding…"
            } else {
                "Hold to cancel"
            };
            let wide = text_width(words, small(24));
            let x = LEFT + WIDE - wide;
            label(words, r(x, 826, wide + 4., 48), small(24), SECONDARY);
            self.describe(
                r(x - 130., 826, wide + 130., 48),
                format!("{sign}: {words}"),
            );
            self.choice_key(x - 12. - sign_width(&sign).max(50.), 850., &sign, face);
            if cancel > 0. {
                fill(r(x, 872, wide * cancel, 5), GOLD, 0.);
            }
        }
        self.moves(r(LEFT, 800, WIDE, 84));
    }
}

#[cfg(test)]
#[test]
fn the_settings_name_the_sound_device_if_there_is_one() {
    assert!(about_volume("LG TV").contains("Playing on: LG TV. "));
    assert!(!about_volume("").contains("Playing on:"));
}
