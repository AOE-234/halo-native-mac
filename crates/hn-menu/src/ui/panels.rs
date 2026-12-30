//! Every page behind the lobby but the guides: the choices, the settings and the films.
use super::{Rect, draw::*, lobby::mode_name, native::*};
use crate::{
    Control, MatchField, PadLabels, Setting, Shelf, Zone,
    room::{COLUMNS, PAGE, ROWS, SKULL_COLUMNS, SKULL_ROWS},
};
use hn_input::Control as Button;

/// Lines of a list.
const LINES: usize = PAGE as usize;
/// Where a page's contents begin.
const TOP: f64 = 158.;

impl Canvas<'_> {
    /// The map picker: pictures, four in a row.
    pub(super) fn map_grid(&mut self, overlay: bool) {
        let room = self.room;
        let p = &room.plan;
        if !overlay {
            let what = p.field_name(p.map_field()).to_lowercase();
            self.choice_title(
                &format!("Choose a {what}"),
                &format!("{}  ·  {}", p.game().name, mode_name(p)),
            );
            // The shelves stand at the right, above the pictures.
            let shelves = room.shelves();
            let shoulders = self.sign_of(Press::Shoulders, "").0;
            let (left, right) = shoulders.split_once(' ').unwrap_or(("LB", "RB"));
            let style = bright(26).center();
            let widths: Vec<_> = shelves
                .iter()
                .map(|s| text_width(s.name(), style) + 40.)
                .collect();
            let signs = [left, right].map(sign_width);
            let mut x = LEFT + WIDE - widths.iter().sum::<f64>() - signs[0] - signs[1] - 16.;
            x += button_sign(left, x, 116., None) + 8.;
            for (shelf, width) in shelves.into_iter().zip(widths) {
                let rect = r(x, 94, width, 44);
                let open = shelf == room.shelf;
                let near = self.is_near(Zone::Shelf(shelf));
                let color = match (open, near) {
                    (true, _) => GOLD,
                    (_, true) => TEXT,
                    _ => SECONDARY,
                };
                label(shelf.name(), rect, style, color);
                if open {
                    fill(r(x + 14., 136, width - 28., 4), GOLD, 0.)
                }
                self.zone(rect, Zone::Shelf(shelf), shelf.name());
                x += width;
            }
            button_sign(right, x + 8., 116., None);
        }
        let shown = room.actions();
        let count = shown.len();
        let index = room.cursor.min(count.saturating_sub(1));
        let page = COLUMNS * ROWS;
        let first = index / page * page;
        let gap = 18.;
        let width = (WIDE - gap * (COLUMNS - 1) as f64) / COLUMNS as f64;
        for (at, &entry) in shown.iter().enumerate().skip(first).take(page) {
            if overlay && !self.is_hot(entry) {
                continue;
            }
            let (column, row) = ((at - first) % COLUMNS, (at - first) / COLUMNS);
            let x = LEFT + column as f64 * (width + gap);
            let rect = r(x, TOP + row as f64 * 222., width, 204);
            if let Zone::Choice(map) = entry {
                self.map_card(map, rect, overlay);
            } else {
                let ink = self.ground(rect, Zone::Random, 10.);
                symbol(
                    "shuffle",
                    r(x + width / 2. - 44., rect.y + 34., 88, 72),
                    ink,
                );
                label(
                    "Surprise me",
                    r(x, rect.y + 126., width, 56),
                    heading(34).center(),
                    ink,
                );
                if !overlay {
                    self.zone(rect, Zone::Random, "Surprise me");
                }
            }
        }
        if !overlay {
            if count == 0 {
                let words = match room.shelf {
                    Shelf::Recent => "Recent maps show up here.",
                    _ => "No favorites yet.",
                };
                let area = r(LEFT, 380, WIDE, 50);
                label(words, area, bright(30).center(), SECONDARY);
                self.describe(area, words);
            }
            let mut hints = vec![
                (Press::Yes, "Return", "Select"),
                (Press::North, "F", "Favorite"),
                (Press::Shoulders, "", "Tab"),
                (Press::Back, "Esc", "Back"),
            ];
            if count == 0 {
                hints.drain(..2);
            }
            self.hints(&hints);
            if count > page {
                self.pager(LEFT + WIDE - 116., FOOT + 14.);
            }
        }
        if count > page && self.hot.is_some() {
            let at = format!("{} of {count}", index + 1);
            let area = r(LEFT + WIDE - 330., FOOT + 14., 196, 42);
            label(at, area, bright(24).right(), SECONDARY);
        }
    }
    fn map_card(&mut self, map: usize, rect: Rect, overlay: bool) {
        let room = self.room;
        let p = &room.plan;
        let field = p.map_field();
        let zone = Zone::Choice(map);
        let hot = self.is_hot(zone);
        let names = if field == MatchField::Rule {
            p.rules.get(map).map(|r| r.name.as_str())
        } else {
            p.maps.get(map).map(|m| m.name.as_str())
        };
        let name = names.unwrap_or_default();
        let caption = r(rect.x, rect.max_y() - 48., rect.width, 48);
        {
            let _clip = clip(rect, 10.);
            if !overlay {
                fill(rect, INK, 0.);
                if let Some(key) = p.key_of(map) {
                    let picture = r(rect.x, rect.y, rect.width, rect.height - 48.);
                    self.art.map_tile(&key, picture);
                }
            }
            fill(caption, if hot { GOLD } else { rgb(0x0c1f33) }, 0.);
        }
        if hot {
            self.board.gold = Some(zone);
            stroke(rect, GOLD, 10., 4.);
            stroke(rect.inset(-6.), GOLD.alpha(0.55), 13., 1.5);
        } else {
            stroke(rect, if self.is_near(zone) { AQUA } else { LINE }, 10., 1.5);
        }
        let ink = if hot { INK } else { TEXT };
        let mut right = caption.max_x() - 14.;
        if p.is_favourite(map) {
            right -= 28.;
            let star = r(right, caption.mid_y() - 13., 28, 26);
            symbol("star.fill", star, if hot { INK } else { GOLD });
        }
        if map == p.selected(field) {
            right -= 32.;
            let mark = r(right, caption.mid_y() - 11., 26, 22);
            symbol("checkmark", mark, if hot { INK } else { GREEN });
        }
        let copies = p.forge_copies(map);
        if room.shelf == Shelf::Forge && copies > 0 {
            let words = format!("{copies} saved");
            let wide = text_width(&words, small(22)) + 10.;
            right -= wide;
            let area = r(right, caption.y, wide, 48);
            label(&words, area, small(22), if hot { INK } else { BLUE });
        }
        let area = r(caption.x + 16., caption.y, right - caption.x - 22., 48);
        label(name, area, heading(28).min(22), ink);
        if !overlay {
            self.zone(rect, zone, name);
        }
    }

    /// Any other choice, as a list with the picture beside it.
    pub(super) fn picker(&mut self, f: MatchField) {
        let room = self.room;
        let p = &room.plan;
        let choices = p.choices(f);
        let count = choices.len();
        let index = room.cursor.min(count.saturating_sub(1));
        let first = index / LINES * LINES;
        let extras = p.has_extras(f);
        self.top(
            &format!("Choose {}", p.field_name(f).to_lowercase()),
            &format!("{}  ·  {}", p.game().name, mode_name(p)),
        );
        for (i, choice) in choices.iter().enumerate().skip(first).take(LINES) {
            let row = r(LEFT, TOP + (i - first) as f64 * 72., 660, 62);
            let zone = Zone::Choice(i);
            let ink = self.ground(row, zone, 7.);
            let area = r(row.x + 22., row.y, row.width - 80., row.height);
            label(choice, area, heading(29).min(22), ink);
            if i == p.selected(f) {
                let mark = r(row.max_x() - 50., row.mid_y() - 12., 28, 24);
                symbol(
                    "checkmark",
                    mark,
                    if self.is_hot(zone) { INK } else { GREEN },
                );
            }
            self.zone(row, zone, choice);
        }
        // The highlighted choice, without changing the match.
        let mut sample = p.clone();
        sample.set(f, index);
        self.map_view(&sample, r(748, TOP, 740, 372));
        let context = match f {
            MatchField::Mode => {
                let what = if sample.mode().mode == 1 {
                    "missions"
                } else {
                    "maps"
                };
                format!("{}  ·  {} {what}", sample.kind(), sample.map_count())
            }
            MatchField::Teams => {
                let sides = sample.team_order(room.party.seats.len().max(2));
                let side = |group| {
                    let players = sides.bytes().enumerate().filter(|&(_, v)| v == group);
                    let names: Vec<_> = players.map(|(i, _)| room.called(i)).collect();
                    names.join(if names.len() > 2 { ", " } else { " & " })
                };
                format!("{} vs {}", side(b'0'), side(b'1'))
            }
            MatchField::Difficulty => mode_name(&sample).into(),
            _ => format!("{}  ·  {}", sample.kind(), sample.level().name),
        };
        let name = sample.value(f);
        label(&name, r(748, 548, 740, 56), heading(44).min(26), TEXT);
        label(&context, r(748, 608, 740, 36), bold(24).min(22), BLUE);
        let detail = if sample.layout().personal() && f == MatchField::Layout {
            "Saved Forge map. Needs mode objectives."
        } else if f == MatchField::Mode {
            crate::Objective::objective(&sample)
        } else {
            sample.detail()
        };
        label(detail, r(748, 656, 740, 142), small(24).multi(), SECONDARY);
        self.describe(
            r(748, 548, 740, 250),
            format!("{name}. {context}. {detail}"),
        );
        let mut hints = vec![(Press::Yes, "Return", "Select")];
        if extras {
            let more = p.options.more;
            hints.push((
                Press::West,
                "X",
                if more { "Main only" } else { "Show all" },
            ))
        }
        self.list_foot(hints, index, count);
    }
    /// The signs below a list, and how far down it is.
    pub(super) fn list_foot(&mut self, mut hints: Vec<Hint>, index: usize, count: usize) {
        if count > LINES {
            hints.push((Press::Shoulders, "", "Page"));
        }
        hints.push((Press::Back, "Esc", "Back"));
        self.hints(&hints);
        if count > LINES {
            self.pager(LEFT + WIDE - 116., FOOT + 14.);
            let area = r(LEFT + WIDE - 330., FOOT + 14., 196, 42);
            let at = format!("{} of {count}", index + 1);
            label(at, area, bright(24).right(), SECONDARY);
        }
    }

    pub(super) fn skulls(&mut self) {
        let room = self.room;
        let p = &room.plan;
        let count = p.choices(MatchField::Skulls).len();
        let on = p.skulls().count_ones();
        let index = room.cursor.min(count.saturating_sub(1));
        let page = SKULL_COLUMNS * SKULL_ROWS;
        let first = index / page * page;
        self.top(
            &format!("Skulls: {on} of {count} on"),
            "Bonus rules for campaign.",
        );
        let width = (WIDE - 32.) / SKULL_COLUMNS as f64;
        for i in first..count.min(first + page) {
            let Some(skull) = p.skull(i) else { continue };
            let (column, row) = ((i - first) % SKULL_COLUMNS, (i - first) / SKULL_COLUMNS);
            let x = LEFT + column as f64 * (width + 16.);
            let rect = r(x, TOP + row as f64 * 132., width, 120);
            let zone = Zone::Choice(i);
            let on = p.skull_is_on(i);
            let ink = self.ground(rect, zone, 9.);
            let hot = self.is_hot(zone);
            let box_ = r(rect.x + 18., rect.y + 15., 32, 32);
            stroke(box_, if hot { INK } else { SECONDARY }, 0., 2.);
            if on {
                symbol("checkmark", box_.inset(5.), if hot { INK } else { GOLD });
            }
            let name = r(rect.x + 66., rect.y + 8., width - 84., 44);
            let color = if on && !hot { GOLD } else { ink };
            label(skull.name, name, heading(29).min(22), color);
            label(
                skull.what,
                r(rect.x + 20., rect.y + 54., width - 34., 62),
                small(22).multi(),
                if hot { INK } else { SECONDARY },
            );
            let state = if on { "on" } else { "off" };
            self.zone(
                rect,
                zone,
                format!("{}, {state}. {}", skull.name, skull.what),
            );
        }
        self.hints(&[
            (Press::Yes, "Return", "Toggle"),
            (Press::Back, "Esc", "Done"),
        ]);
        if count > page {
            let pages = count.div_ceil(page);
            let area = r(LEFT + WIDE - 330., FOOT + 14., 330, 42);
            let at = format!("Page {} of {pages}", first / page + 1);
            label(at, area, bright(24).right(), SECONDARY);
        }
    }

    /// The choices that few people change.
    pub(super) fn more(&mut self) {
        let room = self.room;
        let p = &room.plan;
        self.top(
            "Match setup",
            &format!("{}  ·  {}", p.level().name, mode_name(p)),
        );
        let fields = room.more_fields();
        let offset = usize::from(room.party.seats.len() > 1);
        if offset > 0 {
            self.line_item(
                r(LEFT, TOP, 780, 84),
                Zone::ChangePlaces,
                "Swap seats",
                "",
                None,
            );
        }
        for (i, &f) in fields.iter().enumerate() {
            let row = r(LEFT, TOP + (i + offset) as f64 * 98., 780, 84);
            let arrows = (f != MatchField::Skulls && p.count(f) > 1)
                .then_some([Zone::Next(f, -1), Zone::Next(f, 1)]);
            self.line_item(row, Zone::Field(f), p.field_name(f), &p.value(f), arrows);
        }
        self.map_view(p, r(868, TOP, 620, 324));
        let detail = p.detail();
        let name = match p.mode().mode {
            1 => mode_name(p),
            _ => p.match_name(),
        };
        label(name, r(868, 502, 620, 48), heading(36).min(24), TEXT);
        label(detail, r(868, 558, 620, 240), small(24).multi(), SECONDARY);
        self.describe(r(868, 502, 620, 296), format!("{name}. {detail}"));
        self.hints(&[
            (Press::Yes, "Return", "Select"),
            (Press::Start, "Space", "Play"),
            (Press::Back, "Esc", "Back"),
        ]);
    }

    pub(super) fn opponents(&mut self) {
        let room = self.room;
        let choices = room.ai_modes();
        let pick = room.cursor.min(choices.len().saturating_sub(1));
        self.top("Play vs AI", "Modes with enemies to fight.");
        let step = (644. / choices.len().max(1) as f64).min(74.);
        for (i, &(g, m)) in choices.iter().enumerate() {
            let game = &room.plan.data.games[g];
            let mode = &game.modes[m];
            let row = r(LEFT, TOP + step * i as f64, 660, step - 9.);
            let zone = Zone::Opponent(i);
            let ink = self.ground(row, zone, 7.);
            let what = if mode.mode == 1 {
                "Campaign"
            } else {
                &mode.name
            };
            label(
                &game.short,
                r(row.x + 22., row.y, 250, row.height),
                heading(29).min(22),
                ink,
            );
            let color = if self.is_hot(zone) { INK } else { BLUE };
            label(
                what,
                r(row.x + 280., row.y, 360, row.height),
                bright(26).min(22),
                color,
            );
            self.zone(row, zone, format!("{}, {what}", game.name));
        }
        if let Some(&(g, m)) = choices.get(pick) {
            let mut selected = room.plan.clone();
            selected.change_title(g);
            if selected.mode_id != m {
                selected.change_mode(m);
            }
            if !selected.supports_ai() {
                selected.change_rule(0);
            }
            self.map_view(&selected, r(748, TOP, 740, 372));
            let (name, detail) = match selected.mode().mode {
                5 => ("Firefight", "Fight waves of enemies."),
                2 => ("Spartan Ops", "Short Halo 4 story missions."),
                _ => ("Campaign", "Play the story missions."),
            };
            label(name, r(748, 548, 740, 56), heading(44), TEXT);
            label(detail, r(748, 612, 740, 80), small(25).multi(), SECONDARY);
            self.describe(r(748, 548, 740, 144), format!("{name}. {detail}"));
        }
        self.hints(&[
            (Press::Yes, "Return", "Select"),
            (Press::Back, "Esc", "Back"),
        ]);
    }

    pub(super) fn settings(&mut self) {
        let room = self.room;
        self.top("Settings", "Applies to your next match.");
        for (i, setting) in Setting::ALL.into_iter().enumerate() {
            let row = r(LEFT, TOP + i as f64 * 80., 780, 69);
            let arrows = (!setting.is_held()).then_some([Zone::Adjust(i, -1), Zone::Adjust(i, 1)]);
            let value = room.setting_value(setting);
            self.line_item(row, Zone::Row(i), setting.name(), &value, arrows);
        }
        let index = room.cursor.min(Setting::ALL.len() - 1);
        let setting = Setting::ALL[index];
        let text = match setting {
            Setting::Resolution => {
                "Auto matches your screen, up to 4K. Pick lower if busy scenes slow down."
            }
            Setting::Graphics => {
                "Balanced matches the original games. Performance trims effects for speed. Enhanced shows more detail."
            }
            Setting::FrameRate => {
                "Auto matches your screen, up to 120 fps. Pick 60 fps if motion feels uneven."
            }
            Setting::FieldOfView => {
                "Higher numbers show a wider view. Some games use their own view in split-screen."
            }
            Setting::Volume => &super::match_pages::about_volume(&room.sound),
            Setting::Sound => {
                "Auto uses your TV or monitor, or Mac speakers if it has none. Headphones and AirPods always take priority."
            }
            Setting::Restore => {
                "Resets picture, sound, difficulty, and rules. Keeps everyone’s controls and favorites."
            }
            Setting::Quit => "Closes Halo. All your choices are saved.",
        };
        let card = r(868, TOP, 620, 419);
        panel(card, 12.);
        label(
            setting.name(),
            r(card.x + 30., card.y + 24., 560, 56),
            heading(42).min(28),
            TEXT,
        );
        label(
            text,
            r(card.x + 30., card.y + 106., 560, 285),
            small(30).multi(),
            SECONDARY,
        );
        self.describe(card, format!("{}. {text}", setting.name()));
        self.hints(&[
            (
                Press::Yes,
                "Return",
                if setting.is_held() { "Hold" } else { "Change" },
            ),
            (Press::Back, "Esc", "Back"),
        ]);
    }
    /// Who has which part of the screen, in the players' colours.
    pub(super) fn screen_shares(&mut self, area: Rect) {
        let count = self.room.party.seats.len().clamp(1, 4);
        let height = area.height;
        let screen = r(area.x, area.y, (height * 16. / 9.).min(area.width), height);
        for (i, &color) in SEATS.iter().enumerate().take(count) {
            let cell = split_cell(screen, count, i).inset(3.);
            fill(cell, INK.alpha(0.8), 0.);
            fill(cell, color.alpha(0.2), 0.);
            stroke(cell, color, 0., 2.);
            label(
                format!("P{}", i + 1),
                cell,
                heading(34).center(),
                color.light(),
            );
            if let Some(place) = split_place(count, i) {
                self.describe(cell, format!("Player {}: {place}.", i + 1));
            }
        }
    }

    pub(super) fn controls(&mut self) {
        let room = self.room;
        let i = room.seat.min(3);
        let note = if room.in_game {
            "Changes apply right away."
        } else {
            "Saved for this player."
        };
        self.top(&format!("{} · Controls", room.called(i)), note);
        let (labels, values) = (room.pad_labels(), room.pad_values());
        let named = room.actions().contains(&Zone::Name);
        let (step, height) = if named { (73., 62.) } else { (80., 69.) };
        for (index, zone) in room.actions().into_iter().enumerate() {
            let row = r(LEFT, TOP + index as f64 * step, 780, height);
            if let Zone::Row(n) = zone {
                let arrows = (n < 7).then_some([Zone::Adjust(n, -1), Zone::Adjust(n, 1)]);
                self.line_item(row, zone, labels[n], &values[n], arrows);
            } else {
                self.line_item(row, zone, "Name", &room.called(i), None);
            }
        }
        for (i, color) in SEATS.iter().copied().enumerate() {
            let rect = r(868. + i as f64 * 157., TOP, 149, 54);
            let open = i == room.seat;
            fill(rect, if open { color.alpha(0.3) } else { TILE }, 7.);
            let near = self.is_near(Zone::Tab(i));
            let rim = match (open, near) {
                (true, _) => color,
                (_, true) => AQUA,
                _ => LINE,
            };
            stroke(rect, rim, 7., if open { 2.5 } else { 1. });
            let ink = if open { TEXT } else { color.light() };
            label(format!("P{}", i + 1), rect, heading(29).center(), ink);
            self.zone(rect, Zone::Tab(i), format!("Player {}", i + 1));
        }
        if room.in_game {
            self.live_pad(r(868, TOP + 72., 620, 190));
            self.match_buttons()
        } else {
            self.live_pad(r(868, TOP + 72., 620, 300));
            let scope = room.scope_tip();
            let line = r(868, 554, 620, 70);
            label(&scope, line, bright(30).center().min(22), BLUE);
            self.describe(line, scope);
        }
        self.hints(&[
            (
                Press::Yes,
                "Return",
                match room.current().is_some_and(|zone| room.needs_hold(zone)) {
                    true => "Hold",
                    false => "Change",
                },
            ),
            (Press::Shoulders, "Tab", "Player"),
            (Press::Back, "Esc", "Back"),
        ]);
    }
    /// What this player's controller does at this moment, as it comes from the controller: the settings on this page
    /// (inverting, swapping, dead zone, sensitivity) change nothing in the drawing.
    fn live_pad(&mut self, area: Rect) {
        let room = self.room;
        let i = room.seat.min(3);
        let seat = room.party.seats.get(i);
        let device = seat.filter(|s| s.online).map(|s| &s.device);
        let color = SEATS[i];
        panel(area, 10.);
        let name = match seat {
            Some(s) if !s.online => "Turn back on".into(),
            Some(s) if s.device.kind() == hn_input::Kind::DualSense => "PS5".into(),
            Some(s) => s.device.short_name(),
            None => "Empty seat".into(),
        };
        let title = r(
            area.x + 24.,
            area.y + if room.in_game { 1. } else { 14. },
            area.width - 48.,
            44,
        );
        label(
            name,
            title,
            heading(if room.in_game { 27 } else { 31 }).min(22),
            color.light(),
        );
        let pad = device.map(|d| d.pad).unwrap_or_default();
        let axes = stick_axes(&pad);
        let compact = room.in_game;
        let radius = if compact { 36. } else { 62. };
        let dot_size = if compact { 20. } else { 28. };
        let mid = area.y + if compact { 78. } else { 146. };
        for stick in 0..2 {
            let x = area.x + 92. + stick as f64 * 168.;
            circle(
                r(x - radius, mid - radius, 2. * radius, 2. * radius),
                SECONDARY.alpha(0.5),
                2.,
            );
            fill(r(x - radius, mid - 0.5, 2. * radius, 1), LINE, 0.);
            fill(r(x - 0.5, mid - radius, 1, 2. * radius), LINE, 0.);
            let (dx, dy) = (axes[stick * 2] as f64, axes[stick * 2 + 1] as f64);
            dot(
                x + dx * (radius - dot_size * 0.5),
                mid - dy * (radius - dot_size * 0.5),
                dot_size,
                color,
            );
            let which = if stick == 0 {
                "Left stick"
            } else {
                "Right stick"
            };
            let below = r(x - 84., area.max_y() - 78., 168, 32);
            label(which, below, small(22).center(), SECONDARY);
        }
        for (i, dx, dy) in [(0, 0., 1.), (1, 1., 0.), (2, -1., 0.), (3, 0., -1.)] {
            let face = [Control::SOUTH, Control::EAST, Control::WEST, Control::NORTH];
            let down = pad.buttons & face[i] != 0;
            let travel = if compact { 25. } else { 44. };
            let (x, y) = (area.x + 498. + dx * travel, mid + dy * travel);
            dot(x, y, travel, if down { color } else { LINE });
        }
        let below = r(area.x + 400., area.max_y() - 78., 196, 32);
        label("Buttons", below, small(22).center(), SECONDARY);
        for (i, (button, usual)) in [(Button::LeftTrigger, "LT"), (Button::RightTrigger, "RT")]
            .into_iter()
            .enumerate()
        {
            let x = area.x + 24. + i as f64 * 296.;
            let Some(name) = device.map_or(Some(usual), |d| d.printed(button)) else {
                continue;
            };
            let y = area.max_y() - 40.;
            label(name, r(x, y, 50, 30), bold(22), SECONDARY);
            let track = r(x + 56., y + 9., 216, 12);
            fill(track, LINE, 0.);
            let width = track.width * f64::from(axes[4 + i]);
            fill(Rect { width, ..track }, color, 0.);
        }
    }

    pub(super) fn films(&mut self) {
        let room = self.room;
        let films: Vec<_> = room.game_films().collect();
        let count = films.len();
        let index = room.cursor.min(count.saturating_sub(1));
        let first = index / LINES * LINES;
        self.top("Films", "Newest first.");
        if count == 0 {
            let words = "No films yet.";
            let area = r(LEFT, 380, WIDE, 50);
            label(words, area, bright(28).center(), SECONDARY);
            self.describe(area, words);
        }
        for (row, &(i, film)) in films.iter().enumerate().skip(first).take(LINES) {
            let rect = r(LEFT, TOP + (row - first) as f64 * 72., 900, 62);
            let zone = Zone::Film(i);
            let ink = self.ground(rect, zone, 7.);
            let icon = r(rect.x + 22., rect.mid_y() - 14., 32, 28);
            symbol("film", icon, if self.is_hot(zone) { INK } else { BLUE });
            let area = r(rect.x + 74., rect.y, rect.width - 96., rect.height);
            label(&film.name, area, heading(29).min(22), ink);
            self.zone(rect, zone, &film.name);
        }
        let hints = match count {
            0 => vec![],
            _ => vec![(Press::Yes, "Return", "Watch")],
        };
        self.list_foot(hints, index, count);
    }
}

/// Sticks from -1 to 1 and triggers from 0 to 1: left x and y, right x and y, left and right trigger.
pub(super) fn stick_axes(pad: &hn_abi::services::PadState) -> [f32; 6] {
    let stick = |v: i16| (f32::from(v) / 32767.).clamp(-1., 1.);
    let trigger = |v: u8| f32::from(v) / 255.;
    [
        stick(pad.left_x),
        stick(pad.left_y),
        stick(pad.right_x),
        stick(pad.right_y),
        trigger(pad.left_trigger),
        trigger(pad.right_trigger),
    ]
}
