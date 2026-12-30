//! The match on the left, the controllers on the right. Every hit is a Room action.
use super::{Rect, draw::*, live::fade, native::*};
use crate::{Control, MatchField, MatchPlan, Options, PadLabels, Zone};

pub(super) fn header(art: &Artwork, p: &MatchPlan, height: f64) {
    art.paint_image("logo", r(46, 35, 220, 56), true, 1., 0.5);
    for (icon, title, x, w) in [
        ("gamecontroller", "Controls", 1064, 222),
        ("gearshape", "Settings", 1304, 184),
    ] {
        symbol(icon, r(x, 48, 34, 32), BLUE);
        label(title, r(x + 46, 42, w - 40, 44), bright(27), TEXT);
    }
    line(48., 112., 1440.);
    for (i, g) in p.data.games.iter().enumerate() {
        let chosen = i == p.game_id;
        let card = r(48. + 208. * i as f64, 136, 192, height);
        let card = if chosen { card.inset(-3.) } else { card };
        {
            let _mask = clip(card, 16.);
            fill(card, INK, 0.);
            art.paint_image(
                &format!("cover-{}", g.id),
                card,
                false,
                if chosen {
                    1.
                } else if height <= 140. {
                    0.55
                } else {
                    0.75
                },
                if height <= 140. { 0.15 } else { 0.10 },
            );
            gradient(
                r(card.x, card.max_y() - 104., card.width, 104),
                INK.alpha(0.),
                INK.alpha(0.96),
            );
        }
        stroke(
            card,
            if chosen { GOLD } else { LINE },
            16.,
            if chosen { 3. } else { 1. },
        );
        if chosen {
            stroke(card.inset(-4.), GOLD.alpha(0.52), 18., 1.);
        }
        label(
            &g.short,
            r(card.x, 82. + height, card.width, 54),
            heading(35).center(),
            if chosen { GOLD } else { TEXT },
        );
    }
}

impl Canvas<'_> {
    pub(super) fn modes(&mut self) {
        // The room stays visible behind the chooser. Only the chooser receives hits.
        if !self.art.still_room(self.room, self.scale) {
            let mut behind = Canvas::new(self.room, self.art, self.scale);
            behind.hot = None;
            behind.lobby();
            fill(self.frame, INK.alpha(0.70), 0.);
        }
        let p = &self.room.plan;
        let rows = p.game().modes.len().div_ceil(4);
        let h = 160. + 128. * rows as f64;
        let y = (900. - h) * 0.5;
        let panel = r(100, y, 1336, h);
        fill(panel, rgb(0x0b2035), 20.);
        stroke(panel, BLUE.alpha(0.48), 20., 1.);
        label("Choose a mode", r(144, y + 26., 720, 66), heading(52), TEXT);
        for (x, press, key, action) in [
            (1010, Press::Yes, "Return", "Select"),
            (1250, Press::Back, "Esc", "Back"),
        ] {
            let (key, face) = self.sign_of(press, key);
            let w = self.choice_key(x as f64, y + 59., &key, face);
            self.describe(r(x, y + 26., 206, 66), format!("{key}: {action}"));
            label(
                action,
                r(x as f64 + w + 12., y + 31., 112, 60),
                bright(27),
                TEXT,
            );
            if action == "Back" {
                self.zone(r(x, y + 26., 206, 66), Zone::Close, action);
            }
        }
        for (i, m) in p.game().modes.iter().enumerate() {
            let x = 144. + 316. * (i % 4) as f64;
            let top = y + 118. + 128. * (i / 4) as f64;
            let tile = r(x, top, 300, 112);
            let zone = Zone::Choice(i);
            let hot = self.is_hot(zone);
            let ink = self.ground(tile, zone, 12.);
            let icon = r(x + 20., top + 25., 62, 62);
            if hot {
                dot(icon.mid_x(), icon.mid_y(), 72., INK);
            }
            self.image(&format!("mode-{}", m.id), icon, true);
            let name = m.name.trim_end_matches(" Co-op");
            label(name, r(x + 97., top, 195, 112), heading(30).min(22), ink);
            if i == p.mode_id && !hot {
                stroke(tile, BLUE, 12., 2.);
            }
            self.zone(tile, zone, name);
        }
    }

    /// Paint the pieces shared by every controller state, including their hit targets.
    pub(super) fn fixed_lobby(&mut self) {
        let room = self.room;
        let p = &room.plan;
        let f = self.frame;
        self.art.paint_backdrop("couch", f, || {
            fill(f, INK, 0.);
            self.art.paint_image("backdrop", f, false, 1., 0.5);
            gradient(f, INK.alpha(0.24), INK.alpha(0.75));
        });
        header(self.art, p, 133.);
        for (i, game) in p.data.games.iter().enumerate() {
            self.target(
                r(48. + 208. * i as f64, 136, 192, 133),
                Zone::Game(i),
                &game.name,
            );
        }
        for (x, w, zone, name) in [
            (1064, 222, Zone::Inspect, "Controls"),
            (1304, 184, Zone::Settings, "Settings"),
        ] {
            self.target(r(x - 8, 33, w + 12, 62), zone, name);
        }
        if room.game_films().next().is_some() {
            let area = r(288, 34, 144, 60);
            symbol("film", r(300, 49, 32, 30), BLUE);
            label("Films", r(342, 42, 90, 44), bright(25), TEXT);
            self.target(area, Zone::Films, "Films");
        }
        self.selection();
    }
    pub(super) fn lobby(&mut self) {
        let room = self.room;
        if let Some(mut paper) = self.art.sheet(room, self.scale, false) {
            for hit in paper.hits.drain(..) {
                let b = hit.bounds;
                let rect = Rect::new(
                    (b.x - self.scale.left) / self.scale.factor,
                    (b.y - self.scale.top) / self.scale.factor,
                    b.width / self.scale.factor,
                    b.height / self.scale.factor,
                );
                self.target(rect, hit.zone, hit.label);
            }
            self.board.reading = paper.reading;
            self.board.cut = paper.cut;
            self.board.smallest = paper.smallest;
        } else {
            self.fixed_lobby();
        }
        // The static header is cached across joins. Only Connect depends on capacity.
        if room.party.seats.len() < 4 || room.party.missing().is_some() {
            symbol("plus.circle", r(830, 48, 34, 32), BLUE);
            label("Connect", r(876, 42, 176, 44), bright(27), TEXT);
            self.target(r(822, 33, 228, 62), Zone::Connect, "Connect");
        }
        let focus = if let Some(Zone::Seat(i)) = self.hot {
            Some(i)
        } else {
            None
        };
        room.cards
            .players(self.art, room.inspection.as_ref().map(|_| room.seat), focus);
        self.player_targets();
        self.actions();
        let (words, color) = self.status();
        let alert = matches!(
            room.connecting.bluetooth,
            hn_input::pairing::Bluetooth::Off | hn_input::pairing::Bluetooth::Denied
        ) || room.now < room.notice_until && !room.notice.is_empty()
            || room.party.missing().is_some()
            || self.is_hot(Zone::Continue)
            || self.is_hot(Zone::Play)
                && (room.chosen_checkpoint().is_some()
                    || room
                        .party
                        .seats
                        .iter()
                        .any(|s| s.device.battery.is_some_and(|c| c.is_low())));
        let on_header = |z| {
            matches!(
                z,
                Some(
                    Zone::ChangePlaces
                        | Zone::Films
                        | Zone::Settings
                        | Zone::Connect
                        | Zone::Inspect
                        | Zone::Controls
                )
            ) || matches!(z,Some(Zone::Seat(i)) if i>=room.cards.count)
        };
        if alert && !on_header(self.hot) && !on_header(room.hover) {
            let bar = r(48, 16, 1440, 94);
            fill(bar, INK, 10.);
            let text = bar.inset_by(16., 8.);
            let style = if text_width(&words, bright(25)) > text.width {
                bright(25).center().multi()
            } else {
                bright(25).center()
            };
            label(&words, text, style, color);
        }
        self.describe(r(48, 34, 1440, 60), words);
    }

    fn target(&mut self, area: Rect, zone: Zone, name: impl Into<String>) {
        if self.is_hot(zone) {
            self.board.gold = Some(zone);
            stroke(area.inset(-3.), INK, 12., 6.);
            stroke(area.inset(-3.), GOLD, 12., 3.33);
        } else if self.is_near(zone) {
            stroke(area, AQUA, 12., 2.);
        }
        self.zone(area, zone, name);
    }

    fn selection(&mut self) {
        let p = &self.room.plan;
        let mode = r(48, 298, 616, 181);
        let map = r(48, 495, 616, 273);
        let title = mode_name(p);
        let map_name = if p.mode().is_ops() {
            &p.rule().name
        } else {
            &p.level().name
        };
        let detail = summary(p);
        let fields = p.fields();
        let choose = fields.contains(&MatchField::Mode);
        let change = fields.contains(&p.map_field());
        {
            let _clip = clip(mode, 14.);
            gradient(mode, rgb(0x1b5c93), rgb(0x0f3458));
            fill(
                r(mode.x, mode.y, mode.width, 1.25),
                rgb(0x7cc4f5).alpha(0.60),
                0.,
            );
            self.image(&format!("mode-{}", p.mode().id), r(76, 328, 118, 118), true);
            label(title, r(214, 296, 384, 130), heading(142).min(37), TEXT);
            label(
                &detail,
                r(222, 422, 409, 48),
                bright(29).min(22),
                TEXT.alpha(0.85),
            );
            if choose {
                symbol("chevron.right", r(603, 371, 32, 34), BLUE);
            }
        }
        stroke(mode, LINE, 14., 1.);
        if choose {
            self.target(
                mode,
                Zone::Field(MatchField::Mode),
                format!("Change mode. {title}. {detail}"),
            );
        }
        {
            let _clip = clip(map, 14.);
            let key = p.key();
            let wide = format!("wide-{key}");
            self.art.paint_image(
                if self.art.names.contains_key(&wide) {
                    &wide
                } else {
                    &key
                },
                map,
                false,
                1.,
                0.48,
            );
            // Even on white snow the lettering sits over at least 65% navy.
            gradient(r(48, 566, 616, 103), INK.alpha(0.), INK.alpha(0.65));
            gradient(r(48, 669, 616, 99), INK.alpha(0.65), INK.alpha(0.91));
            label(map_name, r(77, 658, 510, 96), heading(74).min(22), TEXT);
            if change {
                symbol("chevron.right", r(603, 689, 32, 34), TEXT);
            }
        }
        stroke(map, LINE, 14., 1.);
        if change {
            self.target(
                map,
                Zone::Field(p.map_field()),
                format!("Change {}. {map_name}", p.field_name(p.map_field())),
            );
        }
        self.describe(
            r(48, 298, 616, 470),
            format!(
                "{}. {title}. {detail}. {map_name}. {}",
                p.game().name,
                crate::Objective::objective(p)
            ),
        );
    }

    fn player_targets(&mut self) {
        let room = self.room;
        let count = room.cards.count;
        let seats = room.party.seats.len();
        let waiting = room.waiting_pads();
        for i in 0..4 {
            let zone = Zone::Seat(i);
            let x = 688. + 408. * (i % 2) as f64;
            let y = 298. + 244. * (i / 2) as f64;
            let card = r(x, y, 392, if count > 2 { 226 } else { 470 });
            let number = i + 1;
            if i >= count {
                // When the two large cards fill the row, the remaining invitations sit by Controllers.
                let area = if count % 2 == 1 && i == count {
                    card
                } else {
                    r(808. - (4 - i) as f64 * 51., 40, 44, 48)
                };
                if area.width < 100. && (self.is_hot(zone) || self.is_near(zone)) {
                    symbol("plus.circle", area.inset(8.), MUTED.alpha(0.72));
                }
                self.target(
                    area,
                    zone,
                    format!("Player {number}. Connect a controller."),
                );
                continue;
            }
            let name = if let Some(seat) = room.party.seats.get(i) {
                let d = &seat.device;
                let bat = d
                    .battery
                    .filter(|_| seat.online)
                    .map_or(String::new(), |b| format!(", {}% battery", b.percent));
                let place = split_place(seats, i).unwrap_or_default();
                let mut where_ = place.to_string();
                if room.plan.rule().team && seats > 1 {
                    let side = if room.plan.team_order(seats).as_bytes()[i] == b'0' {
                        "Red"
                    } else {
                        "Blue"
                    };
                    where_.push_str(&format!(", {side} team"));
                    if !self.art.layered {
                        label(side, r(x + 20., y + 14., 94, 32), bright(24), TEXT);
                    }
                }
                let leaving = room.party.leave_fraction(i, room.now);
                if leaving > 0. {
                    let track = r(x + 18., card.max_y() - 18., 356, 6);
                    fill(track, LINE, 0.);
                    fill(
                        Rect {
                            width: track.width * leaving,
                            ..track
                        },
                        GOLD,
                        0.,
                    );
                    self.moves(card);
                }
                if d.is_half() {
                    label(
                        "Halo needs both Joy-Cons",
                        r(x + 10., y + 8., 370, 36),
                        bright(23).center(),
                        TEXT,
                    );
                }
                if seat.online {
                    format!(
                        "Player {number}, {where_}, {}{bat}. Controls.",
                        room.names[i].clone().unwrap_or_else(|| d.short_name())
                    )
                } else {
                    format!(
                        "Player {number}, {} disconnected, turn back on.",
                        d.short_name()
                    )
                }
            } else if let Some(pending) = room.cards.pending(i) {
                format!("{}. {}.", pending.kind.name(), pending.label())
            } else if let Some(d) = waiting
                .get(i - seats)
                .filter(|_| room.party.missing().is_none())
            {
                format!("{}. Press a button to join.", d.short_name())
            } else {
                format!("Player {number}. Connect a controller.")
            };
            self.zone(card, zone, name);
            if self.is_hot(zone) {
                self.board.gold = Some(zone);
            }
            if self.is_near(zone) {
                stroke(card, AQUA, 14., 2.);
            }
            if i < seats {
                let close = r(card.max_x() - 48., y + 4., 44, 44);
                let remove = Zone::Remove(i);
                if self.is_near(zone) || self.is_near(remove) || !room.party.seats[i].online {
                    symbol(
                        "xmark",
                        close.inset(11.),
                        if self.is_near(remove) { ALERT } else { TEXT },
                    );
                }
                self.zone(close, remove, format!("Remove player {number}"));
            }
        }
    }
    fn actions(&mut self) {
        let room = self.room;
        let show = room.cards.seats_present()
            || !room.party.latest.is_empty()
            || room.keys
            || room.hover.is_some()
            || self.hot != Some(Zone::Play);
        let t = if !show {
            0.
        } else if room.cards.seats_present() {
            room.cards.footer_progress()
        } else {
            1.
        };
        let main = &room.rows()[1];
        let extras = main
            .iter()
            .copied()
            .filter(|z| matches!(z, Zone::Opponents | Zone::Continue));
        let mut pos = 1018.;
        let mut buttons = vec![(Zone::Play, r(1032, 802, 456, 64))];
        if main.contains(&Zone::More) {
            pos = 750.;
            buttons.push((Zone::More, r(pos, 802, 258, 64)));
        }
        for zone in extras {
            let w = if zone == Zone::Continue { 258. } else { 191. };
            pos -= w + 14.;
            buttons.push((zone, r(pos, 802, w, 64)));
        }
        fade(t, || {
            line(48., 788., 1440.);
            let keys = self.sign_of(Press::Shoulders, "").0;
            let (left, right) = keys.split_once(' ').unwrap_or(("LB", "RB"));
            for (x, key, bit) in [(48, left, Control::LB), (106, right, Control::RB)] {
                let cap = r(x, 815, 50, 34);
                let (tint, lit) = room.cards.bumper(bit);
                fill(cap, tint.alpha(lit), 6.);
                stroke(cap, SECONDARY, 6., 1.5);
                label(
                    key,
                    r(x, 817, 50, 34),
                    bright(22).center(),
                    if lit > 0.5 { INK } else { TEXT },
                );
            }
            label("Game", r(170, 809, 118, 52), bright(27), TEXT);
            if pos > 512. {
                let (key, face) = self.sign_of(Press::Yes, "Return");
                let w = self.choice_key(291., 832., &key, face);
                let action = match self.hot {
                    Some(Zone::Seat(i)) if i < room.party.seats.len() => "Controls",
                    Some(Zone::Seat(_)) => "Connect",
                    _ => "Select",
                };
                self.describe(r(291, 809, pos - 291., 52), format!("{key}: {action}"));
                label(
                    action,
                    r(305. + w, 809, pos - 318. - w, 52),
                    bright(27).min(22),
                    TEXT,
                );
            }
        });
        for (zone, rect) in buttons {
            let title = self.main_name(zone);
            let hot = self.is_hot(zone);
            let ink = if hot { INK } else { TEXT };
            if hot {
                self.board.gold = Some(zone);
            }
            fade(t, || {
                fill(rect, if hot { GOLD } else { TILE }, 12.);
                stroke(rect, if self.is_near(zone) { AQUA } else { LINE }, 12., 1.);
                let (title, style) = match zone {
                    Zone::Continue => ("Continue", heading(33)),
                    Zone::Opponents => ("Play vs AI", heading(31)),
                    Zone::More => (title.as_str(), heading(35)),
                    _ => (title.as_str(), heading(38).spaced(1.6)),
                };
                let icon = match zone {
                    Zone::More => Some("ellipsis"),
                    Zone::Play if title == "PLAY" => Some("line.3.horizontal"),
                    _ => None,
                };
                let mut words = rect.inset_by(12., 0.);
                if let Some(icon) = icon {
                    let key = room.live_pad().map_or("Menu", PadLabels::menu_name);
                    let x = rect.mid_x() - text_width(title, style) * 0.5 - 26.;
                    if zone == Zone::Play {
                        self.describe(rect, format!("{key}: Play"));
                    }
                    if zone == Zone::Play && key != "Menu" {
                        let width = (text_width(key, bright(22)) + 20.).max(38.);
                        let origin = x + 19. - width;
                        let cap = r(origin, 815, width, 38);
                        stroke(cap, ink, 6., 2.);
                        label(key, cap, bright(22).center(), ink);
                    } else {
                        if zone == Zone::Play {
                            dot(x, 834., 38., ink);
                        }
                        symbol(
                            icon,
                            r(x - 14., 820, 28, 28),
                            if zone == Zone::More {
                                ink
                            } else if hot {
                                GOLD
                            } else {
                                INK
                            },
                        );
                    }
                    words.x += 25.;
                }
                label(title, words, style.center().min(22), ink);
            });
            self.zone(rect, zone, title);
        }
    }

    /// What the first button does now, and the names of its neighbours.
    fn main_name(&self, zone: Zone) -> String {
        let room = self.room;
        let p = &room.plan;
        let party = &room.party;
        match zone {
            Zone::Play if party.seats.is_empty() => "Press a button".into(),
            Zone::Play if party.missing().is_some() => {
                format!("Waiting for P{}", party.missing().unwrap() + 1)
            }
            Zone::Play if room.is_starting() => "Starting…".into(),
            Zone::Play if p.mode().id == "forge" => "Open Forge".into(),
            Zone::Play if room.offers_opponents() => "Explore alone".into(),
            Zone::Play => "PLAY".into(),
            Zone::Opponents => "Play vs AI".into(),
            Zone::Continue => {
                let name = room.resumable_name().unwrap_or_default();
                format!("Continue: {name}")
            }
            Zone::Field(MatchField::Mode) => "Change mode".into(),
            Zone::Field(field) => format!("Change {}", p.field_name(field).to_lowercase()),
            _ => "Match setup".into(),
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
            let words = format!("P{} disconnected. Turn back on.", i + 1);
            return (words, ALERT);
        }
        use hn_input::pairing::Bluetooth;
        match room.connecting.bluetooth {
            Bluetooth::Off => return ("Turn on Bluetooth on your Mac".into(), ALERT),
            Bluetooth::Denied => return (hn_input::words::BT_DENIED.into(), ALERT),
            _ => {}
        }
        let low = party.seats.iter().enumerate().find_map(|(i, s)| {
            let charge = s.device.battery.filter(|c| c.is_low())?;
            let percent = charge.percent;
            Some(format!("P{} low battery ({percent}%).", i + 1))
        });
        let words = match self.hot {
            Some(Zone::Play) if low.is_some() => return (low.unwrap_or_default(), ALERT),
            _ if party.seats.is_empty() && room.waiting_pads().is_empty() => {
                "Turn on or plug in a controller.".into()
            }
            _ if party.seats.is_empty() => "Press a button to join.".into(),
            Some(Zone::Continue) => match room.resumable() {
                Some(saved) if saved.begins_again() => {
                    let words = "Starts mission over. Checkpoint kept.";
                    return (words.into(), GOLD);
                }
                Some(saved) if saved.guessed => {
                    // Whoever played on Legendary has to know before they press it.
                    let level = Options::DIFFICULTIES.get(saved.difficulty as usize);

                    let words = format!(
                        "Resumes on {}. Checkpoint partly read.",
                        level.unwrap_or(&"Normal")
                    );
                    return (words, GOLD);
                }
                Some(saved) => {
                    let level = Options::DIFFICULTIES.get(saved.difficulty as usize);
                    let s = if saved.players == 1 { "" } else { "s" };

                    format!(
                        "Checkpoint · {} player{s} · {}",
                        saved.players,
                        level.unwrap_or(&"Normal"),
                    )
                }
                None => String::new(),
            },
            Some(Zone::Play) if room.chosen_checkpoint().is_some() => {
                "Starts mission from the beginning.".into()
            }
            Some(Zone::Play) if room.offers_opponents() => "Empty map. No enemies here.".into(),
            Some(Zone::Opponents) => "Pick a mode with enemies.".into(),
            _ if party.seats.len() == 1 => "Ready. Friends can join anytime.".into(),
            _ => format!("{} players ready.", party.seats.len()),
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
}
/// "Campaign", also for those who play it alone.
pub(super) fn mode_name(p: &MatchPlan) -> &str {
    if p.mode().mode == 1 {
        "Campaign"
    } else {
        &p.mode().name
    }
}

fn summary(p: &MatchPlan) -> String {
    if p.mode().is_coop() {
        let difficulty = p.value(MatchField::Difficulty);
        return if p.skulls() != 0 {
            format!("{difficulty}  ·  {} skulls", p.skulls().count_ones())
        } else {
            format!("{difficulty}  ·  {}", p.kind())
        };
    }
    let rule = p.rule();
    let detail = rule
        .detail
        .trim_end_matches('.')
        .rsplit(". ")
        .next()
        .unwrap_or_default();
    let score = detail
        .split(" · ")
        .next()
        .unwrap_or_default()
        .trim_end_matches(" to win");
    let first = if rule.name == p.mode().name {
        p.kind()
    } else {
        &rule.name
    };
    if score.starts_with(|c: char| c.is_ascii_digit()) {
        let combined = format!("{first}  ·  {score}");
        if text_width(&combined, bright(22)) < 405. {
            return combined;
        }
    }
    if text_width(first, bright(22)) < 405. {
        first.to_string()
    } else {
        p.kind().into()
    }
}
