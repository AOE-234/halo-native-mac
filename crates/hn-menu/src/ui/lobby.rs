//! The lobby: the row of games, the chosen map as the whole page with what can be done with it, and the four players.
use super::{Rect, draw::*, native::*};
use crate::{Device, MatchField, MatchPlan, Options, PadLabels, Seat, Zone};

impl Canvas<'_> {
    pub(super) fn lobby(&mut self) {
        self.hero();
        self.game_strip();
        self.main_buttons();
        for i in 0..4 {
            let rect = r(LEFT + i as f64 * 364., 540, 348, 202);
            self.player(i, rect);
        }
        self.links();
        let mut hints: Vec<Hint> = vec![
            (Press::Start, "Space", "Play"),
            (Press::Yes, "Return", "Select"),
            (Press::Shoulders, "", "Game"),
            (Press::West, "R", "Surprise me"),
            (Press::North, "C", "My controls"),
        ];
        if !self.room.party.seats.is_empty() {
            hints.push((Press::View, "", "Hold to leave"))
        }
        self.hints(&hints);
    }

    /// The map's picture over the whole page, darkest where there is writing.
    fn hero(&self) {
        let f = self.frame;
        let key = self.room.plan.key();
        let large = format!("loading-{key}");
        self.art.paint_backdrop(&key, f, || {
            fill(f, INK, 0.);
            let there = self.art.names.contains_key(&large);
            self.image(if there { &large } else { &key }, f, false);
            fill(f, INK.alpha(0.06), 0.);
            gradient(
                r(f.x, f.y, f.width, f.height * 0.3),
                INK.alpha(0.86),
                INK.alpha(0.),
            );
            // The pictures of the versus maps have a plan of the map on their left half, just where the writing is.
            let (solid, dark) = if self.room.plan.mode().mode == 3 {
                (0.3, 0.94)
            } else {
                (0., 0.76)
            };
            let edge = f.width * solid;
            fill(r(f.x, f.y, edge, f.height), INK.alpha(dark), 0.);
            gradient_across(
                r(f.x + edge, f.y, f.width * 0.72 - edge, f.height),
                INK.alpha(dark),
                INK.alpha(0.),
            );
            gradient(
                r(f.x, f.y + f.height * 0.42, f.width, f.height * 0.58),
                INK.alpha(0.),
                INK.alpha(0.97),
            );
        });
    }

    fn game_strip(&mut self) {
        let p = &self.room.plan;
        let on_strip = matches!(self.hot, Some(Zone::Game(_)));
        self.image("logo", r(LEFT, 28, 160, 40), true);
        let shoulders = self.sign_of(Press::Shoulders, "").0;
        let (left, right) = shoulders.split_once(' ').unwrap_or(("LB", "RB"));
        let start = 226. + button_sign(left, 226., 48., None) + 12.;
        let end = LEFT + WIDE - sign_width(right) - 12.;
        button_sign(right, end + 12., 48., None);
        let games = &p.data.games;
        let step = (end - start + 8.) / games.len() as f64;
        for (i, game) in games.iter().enumerate() {
            let chip = r(start + i as f64 * step, 24, step - 8., 48);
            let zone = Zone::Game(i);
            let chosen = i == p.game_id;
            let style = heading(27).center().min(22);
            if chosen && on_strip {
                let ink = self.ground(chip, zone, 7.);
                label(&game.short, chip.inset_by(4., 0.), style, ink);
            } else {
                if chosen {
                    fill(chip, GOLD.alpha(0.2), 7.);
                    stroke(chip, GOLD, 7., 2.);
                } else if self.is_near(zone) {
                    stroke(chip, AQUA, 7., 2.)
                }
                let color = if chosen { GOLD } else { SECONDARY };
                label(&game.short, chip.inset_by(4., 0.), style, color);
            }
            self.zone(chip, zone, &game.name);
        }
        line(LEFT, 90., WIDE);
    }

    fn main_buttons(&mut self) {
        let room = self.room;
        let p = &room.plan;
        let mode = mode_name(p);
        eyebrow(&format!("{}  ·  {mode}", p.game().name), LEFT, 118., 1100.);
        label(
            &p.level().name,
            r(LEFT, 150, WIDE, 100),
            heading(84).min(44),
            TEXT,
        );
        let mut about = vec![];
        for field in [MatchField::Rule, MatchField::Layout, MatchField::Difficulty] {
            let value = p.value(field);
            let told = match field {
                // "Slayer, Slayer" says nothing.
                MatchField::Rule => p.mode().mode != 1 && value != mode,
                MatchField::Layout => p.layouts.len() > 1,
                _ => p.mode().is_coop(),
            };
            if told {
                about.push(match field {
                    MatchField::Layout => format!("{value} layout"),
                    _ => value,
                })
            }
        }
        if p.skulls() != 0 {
            about.push(format!("Skulls: {}", p.value(MatchField::Skulls)))
        }
        about.push(match room.party.seats.len() {
            0 => "1 to 4 players".into(),
            1 => "1 player".into(),
            n => format!("{n} players"),
        });
        let about = about.join("  ·  ");
        label(&about, r(LEFT, 252, WIDE, 38), small(27).min(22), TEXT);
        let goal = crate::Objective::objective(p);
        label(goal, r(LEFT, 298, 860, 68), small(23).multi(), SECONDARY);
        self.describe(
            r(LEFT, 118, WIDE, 248),
            format!(
                "{}. {}. {mode}. {about}. {goal}",
                p.level().name,
                p.game().name
            ),
        );

        let buttons = room.rows()[1].clone();
        let names: Vec<_> = buttons.iter().map(|&z| self.main_name(z)).collect();
        let style = bright(28);
        let widths: Vec<_> = names.iter().map(|n| text_width(n, style) + 56.).collect();
        // All on one line, however long a mission's name is.
        let gap = 14.;
        let room_there = WIDE - gap * (names.len() - 1) as f64;
        let part = (room_there / widths.iter().sum::<f64>()).min(1.);
        let mut x = LEFT;
        for ((zone, name), width) in buttons.into_iter().zip(names).zip(widths) {
            let rect = r(x, 384, width * part, 68);
            let ink = self.ground(rect, zone, 9.);
            label(&name, rect.inset_by(12., 0.), style.center().min(22), ink);
            self.zone(rect, zone, name);
            x = rect.max_x() + gap;
        }
        let (words, color) = self.status();
        let area = r(LEFT, 468, WIDE, 44);
        label(&words, area, bright(25).min(22), color);
        self.describe(area, words);
        if room.is_starting() {
            self.moves(r(LEFT, 380, WIDE, 140))
        }
    }

    /// What the first button does now, and the names of its neighbours.
    fn main_name(&self, zone: Zone) -> String {
        let room = self.room;
        let p = &room.plan;
        let party = &room.party;
        match zone {
            Zone::Play if party.seats.is_empty() => {
                let button = room
                    .waiting_pads()
                    .first()
                    .map_or("A OR ×", |d| d.confirm_name())
                    .to_owned();
                format!("PRESS {button} TO JOIN")
            }
            Zone::Play if party.missing().is_some() => "WAITING FOR A CONTROLLER".into(),
            Zone::Play if room.is_starting() => "STARTING…".into(),
            Zone::Play if room.played => "PLAY AGAIN".into(),
            Zone::Play if p.mode().id == "forge" => "OPEN FORGE".into(),
            Zone::Play if room.offers_opponents() => "EXPLORE ALONE".into(),
            Zone::Play => "PLAY".into(),
            Zone::Opponents => "Play vs AI".into(),
            Zone::Continue => {
                let name = room.resumable_name().unwrap_or_default();
                format!("Continue: {name}")
            }
            Zone::Field(MatchField::Mode) => "Change mode".into(),
            Zone::Field(field) => format!("Change {}", p.field_name(field).to_lowercase()),
            _ => "More".into(),
        }
    }

    /// The one line below the buttons: a message, what is in the way, or what the selected button is about.
    fn status(&self) -> (String, Color) {
        let room = self.room;
        let party = &room.party;
        if room.now < room.notice_until && !room.notice.is_empty() {
            return (room.notice.clone(), GOLD);
        }
        if let Some(i) = party.missing() {
            let words = format!(
                "Player {}’s controller is gone. Turn it on, or press A or × on another one.",
                i + 1
            );
            return (words, ALERT);
        }
        let low = party.seats.iter().enumerate().find_map(|(i, s)| {
            let charge = s.device.battery.filter(|c| c.is_low())?;
            let percent = charge.percent;
            Some(format!("Player {}’s controller is low: {percent}%.", i + 1))
        });
        let words = match self.hot {
            Some(Zone::Play) if low.is_some() => return (low.unwrap_or_default(), ALERT),
            _ if party.seats.is_empty() && room.waiting_pads().is_empty() => {
                "Plug in a controller, or turn on one that was connected before.".into()
            }
            _ if party.seats.is_empty() => {
                "Everybody presses A or × on their own controller. The first is player 1.".into()
            }
            Some(Zone::Continue) => match room.resumable() {
                Some(saved) if saved.guessed => {
                    // Whoever played on Legendary has to know before they press it.
                    let level = Options::DIFFICULTIES.get(saved.difficulty as usize);
                    let skulls = if saved.skulls == 0 {
                        "without"
                    } else {
                        "with its"
                    };
                    let words = format!(
                        "Part of this checkpoint can’t be read. It goes on in {}, {skulls} skulls.",
                        level.unwrap_or(&"Normal")
                    );
                    return (words, GOLD);
                }
                Some(saved) => {
                    let level = Options::DIFFICULTIES.get(saved.difficulty as usize);
                    let s = if saved.players == 1 { "" } else { "s" };
                    let made = saved.instead.as_ref().map(|when| {
                        let minutes = saved.played.unwrap_or(0) / 60;
                        let s = if minutes == 1 { "" } else { "s" };
                        format!("  ·  {when}, after {minutes} minute{s} of play")
                    });
                    format!(
                        "From the last checkpoint  ·  {} player{s}  ·  {}{}",
                        saved.players,
                        level.unwrap_or(&"Normal"),
                        made.unwrap_or_default()
                    )
                }
                None => String::new(),
            },
            Some(Zone::Play) if room.chosen_checkpoint().is_some() => {
                "Starts the mission from the beginning, not from your checkpoint.".into()
            }
            Some(Zone::Play) if room.offers_opponents() => {
                "Look around this map on your own. Nobody else is there.".into()
            }
            Some(Zone::Opponents) => "Choose a game with computer enemies.".into(),
            _ if party.seats.len() == 1 => {
                "Ready. Friends can still join with their own controllers.".into()
            }
            _ => format!("Ready for {} players.", party.seats.len()),
        };
        (words, TEXT)
    }

    pub(super) fn map_view(&self, p: &MatchPlan, rect: Rect) {
        {
            let _clip = clip(rect, 11.);
            fill(rect, TILE, 0.);
            self.image(&p.key(), rect, false);
            let h = rect.height;
            gradient(
                r(rect.x, rect.y + h * 0.44, rect.width, h * 0.56),
                INK.alpha(0.),
                INK.alpha(0.98),
            );
            label(
                &p.level().name,
                r(rect.x + 22., rect.max_y() - 92., rect.width - 44., 50),
                heading(40).min(24),
                TEXT,
            );
            label(
                &p.game().name,
                r(rect.x + 23., rect.max_y() - 46., rect.width - 46., 32),
                small(22),
                SECONDARY,
            );
        }
        stroke(rect, BLUE.alpha(0.38), 11., 1.);
    }

    fn player(&mut self, i: usize, rect: Rect) {
        let room = self.room;
        let zone = Zone::Seat(i);
        let hot = self.is_hot(zone);
        let color = SEATS[i];
        let seat = room.party.seats.get(i);
        let here = seat.is_some_and(|s| s.online);
        {
            let _clip = clip(rect, 10.);
            fill(
                rect,
                INK.alpha(if seat.is_some() { 0.86 } else { 0.62 }),
                0.,
            );
            if here {
                fill(rect, color.alpha(0.12), 0.)
            }
            let bar = if seat.is_some() {
                color
            } else {
                color.alpha(0.4)
            };
            fill(r(rect.x, rect.y, rect.width, 6), bar, 0.);
        }
        if hot {
            self.board.gold = Some(zone);
            stroke(rect, GOLD, 10., 3.);
            stroke(rect.inset(-6.), GOLD.alpha(0.55), 13., 1.5);
        } else {
            stroke(rect, if self.is_near(zone) { AQUA } else { LINE }, 10., 1.);
        }
        let x = rect.x + 20.;
        let wide = rect.width - 40.;
        label(
            format!("P{}", i + 1),
            r(x, rect.y + 16., 70, 46),
            heading(40),
            color.light(),
        );
        let Some(seat) = seat else {
            return self.empty_seat(i, rect);
        };
        let device = &seat.device;
        let name = device.short_name();
        let place = split_place(room.party.seats.len(), i).unwrap_or_default();
        let mut where_ = place.to_owned();
        if room.plan.rule().team && room.party.seats.len() >= 2 {
            let side = room.plan.team_order(room.party.seats.len()).as_bytes()[i];
            let team = if side == b'0' {
                "red team"
            } else {
                "blue team"
            };
            where_ = format!("{place}, {team}");
        }
        self.battery(seat, r(rect.max_x() - 176., rect.y + 20., 112, 38));
        label(
            &name,
            r(x, rect.y + 72., wide, 42),
            bright(28).min(22),
            TEXT,
        );
        let waiting = room.waiting_pads();
        let takes = waiting
            .first()
            .filter(|_| room.party.missing() == Some(i))
            .map(|pad| format!("Press {} to take over", pad.confirm_name()));
        let warning = match () {
            _ if takes.is_some() => takes.as_deref(),
            _ if !seat.online => Some("Turn it on again"),
            _ if device.is_half() => Some("Needs both Joy-Cons"),
            _ => None,
        };
        let leaving = room.party.leave_fraction(i, room.now);
        let (words, ink) = match warning {
            _ if leaving > 0. => ("Keep holding to leave", GOLD),
            Some(words) => (words, ALERT),
            None => (&*where_, SECONDARY),
        };
        label(words, r(x, rect.y + 116., wide, 36), small(24).min(22), ink);
        if leaving > 0. {
            let track = r(x, rect.max_y() - 30., wide, 10);
            fill(track, LINE, 0.);
            let width = wide * leaving;
            fill(Rect { width, ..track }, GOLD, 0.);
            self.moves(rect);
        } else if hot {
            label(
                "Open the controls",
                r(x, rect.y + 154., wide, 34),
                small(22),
                GOLD,
            );
        }
        self.zone(
            rect,
            zone,
            match device.battery {
                Some(charge) => {
                    let percent = charge.percent;
                    format!(
                        "Player {}, {where_}, {name}, battery {percent}%. Controls",
                        i + 1
                    )
                }
                None => format!("Player {}, {where_}, {name}. Controls", i + 1),
            },
        );
        let close = r(rect.max_x() - 50., rect.y + 16., 40, 42);
        let color = if self.is_near(Zone::Remove(i)) {
            ALERT
        } else {
            MUTED
        };
        symbol("xmark", close.inset(11.), color);
        self.zone(close, Zone::Remove(i), format!("Remove player {}", i + 1));
    }

    fn battery(&self, seat: &Seat, rect: Rect) {
        let Some(charge) = seat.device.battery.filter(|_| seat.online) else {
            return;
        };
        let color = match charge.percent {
            _ if charge.is_low() => ALERT,
            0..=40 => GOLD,
            _ => GREEN,
        };
        let style = bold(24).right();
        let words = format!("{}%", charge.percent);
        label(&words, rect, style, color);
        let x = rect.max_x() - text_width(&words, style) - 48.;
        let body = r(x, rect.mid_y() - 8., 34, 17);
        stroke(body, color, 0., 2.);
        fill(r(body.max_x(), rect.mid_y() - 3.5, 3, 8), color, 0.);
        let inside = body.inset(4.);
        let width = inside.width * f64::from(charge.percent.min(100)) / 100.;
        fill(Rect { width, ..inside }, color, 0.);
        if charge.charging {
            symbol("bolt.fill", r(body.mid_x() - 8., body.y - 3., 16, 22), TEXT);
        }
    }

    fn empty_seat(&mut self, i: usize, rect: Rect) {
        let room = self.room;
        let waiting = room.waiting_pads();
        // While somebody's controller is gone, the next one that is pressed takes their place, not this one.
        let free = room.party.missing().is_none();
        let pad = waiting
            .get(i - room.party.seats.len())
            .filter(|_: &&&Device| free);
        let x = rect.x + 20.;
        let wide = rect.width - 40.;
        let (first, second, ink) = match pad {
            Some(pad) => (
                format!("Press {} to join", pad.confirm_name()),
                pad.short_name(),
                GOLD,
            ),
            None => (
                "Free".into(),
                if self.is_hot(Zone::Seat(i)) {
                    "Connect a controller".into()
                } else {
                    "Plug in a controller".into()
                },
                SECONDARY,
            ),
        };
        label(
            &first,
            r(x, rect.y + 72., wide, 42),
            bright(28).min(22),
            ink,
        );
        label(
            &second,
            r(x, rect.y + 116., wide, 36),
            small(24).min(22),
            SECONDARY,
        );
        self.zone(
            rect,
            Zone::Seat(i),
            format!("Player {}. {first}. {second}", i + 1),
        );
    }

    /// Everything that is not about this match.
    fn links(&mut self) {
        let links = self.room.rows()[3].clone();
        let width = (WIDE - 14. * (links.len() - 1) as f64) / links.len() as f64;
        for (i, zone) in links.into_iter().enumerate() {
            let (name, icon) = match zone {
                Zone::ChangePlaces => ("Change places", "arrow.left.arrow.right"),
                Zone::Films => ("Films", "film"),
                Zone::Guide => ("How to play", "questionmark.circle"),
                Zone::Controls => ("Controllers", "gamecontroller"),
                _ => ("Settings", "gearshape"),
            };
            let rect = r(LEFT + i as f64 * (width + 14.), 762, width, 50);
            self.control(name, rect, zone, Some(icon));
        }
    }
}

/// "Campaign", also for those who play it alone.
pub(super) fn mode_name(p: &MatchPlan) -> &str {
    if p.mode().mode == 1 {
        "Campaign"
    } else {
        &p.mode().name
    }
}
