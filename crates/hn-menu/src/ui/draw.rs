//! The canvas the pages are painted on, after Halo Couch's `lobby/src/drawing/mod.rs`. One thing on a page is gold, and
//! it is what the confirm button does; buttons look like those of the controller that was used last.
use super::{Artwork, Board, BoardScale, Hit, Rect, native::*};
use crate::{Device, Room, ScreenPage, Zone};
use hn_input::{Control, Family, Kind};

/// Where "Hold" and the button's sign, this wide, go at the right end of a line.
fn hold_places(rect: Rect, sign: f64) -> (Rect, Rect) {
    let x = rect.max_x() - 22. - sign;
    (
        r(rect.x, rect.y, x - 8. - rect.x, rect.height),
        r(x, rect.mid_y() - 19., sign, 38),
    )
}

/// The left edge of everything, and the width between both edges.
pub(super) const LEFT: f64 = 48.;
pub(super) const WIDE: f64 = 1440.;
/// Where the line above the button signs is.
pub(super) const FOOT: f64 = 830.;

pub(super) fn r(
    x: impl Into<f64>,
    y: impl Into<f64>,
    w: impl Into<f64>,
    h: impl Into<f64>,
) -> Rect {
    Rect::new(x.into(), y.into(), w.into(), h.into())
}
// Use the same positions for the seating list, guide, match loading screen
// and display settings. Three-player sessions give the first seat the top.
pub(super) fn split_place(seats: usize, index: usize) -> Option<&'static str> {
    match (seats, index) {
        (1, 0) => Some("Full screen"),
        (2 | 3, 0) => Some("Top"),
        (2, 1) => Some("Bottom"),
        (4, 0) => Some("Top left"),
        (4, 1) => Some("Top right"),
        (3, 1) | (4, 2) => Some("Bottom left"),
        (3, 2) | (4, 3) => Some("Bottom right"),
        _ => None,
    }
}
pub(super) fn split_cell(box_: Rect, seats: usize, index: usize) -> Rect {
    if seats == 1 {
        return box_;
    }
    let width = if seats == 2 || seats == 3 && index == 0 {
        box_.width
    } else {
        box_.width * 0.5
    };
    let (col, row) = match seats {
        2 => (0, index),
        3 => (index.saturating_sub(1), usize::from(index > 0)),
        _ => (index % 2, index / 2),
    };
    let h = box_.height / 2.;
    r(
        box_.x + width * col as f64,
        box_.y + h * row as f64,
        width,
        h,
    )
}
pub(super) fn panel(rect: Rect, cut: f64) {
    fill(rect, TILE, cut);
    stroke(rect, LINE, cut, 1.)
}
pub(super) fn eyebrow(name: &str, x: f64, y: f64, w: f64) {
    label(
        name.to_uppercase(),
        r(x, y, w, 30),
        bold(22).spaced(2.),
        BLUE,
    );
}

/// What a button on a controller is for in the menu.
#[derive(Clone, Copy)]
pub(super) enum Press {
    Yes,
    Back,
    West,
    North,
    Shoulders,
    Start,
}
/// One sign at the bottom of a page: the button, the key that does the same, and what it does.
pub(super) type Hint<'a> = (Press, &'a str, &'a str);

pub(super) struct Canvas<'a> {
    pub(super) room: &'a Room,
    pub(super) art: &'a Artwork,
    pub(super) scale: BoardScale,
    pub(super) frame: Rect,
    pub(super) hot: Option<Zone>,
    pub(super) board: Board,
}

impl<'a> Canvas<'a> {
    pub(super) fn new(room: &'a Room, art: &'a Artwork, scale: BoardScale) -> Self {
        Self {
            room,
            art,
            scale,
            frame: scale.frame,
            hot: room.current(),
            board: Board::default(),
        }
    }
    pub(super) fn zone(&mut self, rect: Rect, zone: Zone, label: impl Into<String>) {
        self.board.hits.push(Hit {
            label: label.into(),
            bounds: self.scale.rect(rect),
            zone,
        });
    }
    pub(super) fn describe(&mut self, rect: Rect, text: impl Into<String>) {
        self.board
            .reading
            .push((self.scale.rect(rect), text.into()));
    }
    /// The confirm button does this now.
    pub(super) fn is_hot(&self, zone: Zone) -> bool {
        self.hot == Some(zone)
    }
    /// The mouse is over it. It is lit, but only a click takes it.
    pub(super) fn is_near(&self, zone: Zone) -> bool {
        self.room.hover == Some(zone)
    }
    /// This part of the page moves by itself.
    pub(super) fn moves(&mut self, rect: Rect) {
        let rect = self.scale.rect(rect.inset(-3.));
        self.board.moving = Some(match self.board.moving {
            Some(old) => {
                let (x, y) = (old.x.min(rect.x), old.y.min(rect.y));
                let (right, low) = (old.max_x().max(rect.max_x()), old.max_y().max(rect.max_y()));
                Rect::new(x, y, right - x, low - y)
            }
            None => rect,
        });
    }
    pub(super) fn image(&self, key: &str, rect: Rect, fit: bool) {
        self.art.paint_image(key, rect, fit, 1., 0.5)
    }
    /// The ground of something that can be chosen. Gives the colour to write on it with.
    pub(super) fn ground(&mut self, rect: Rect, zone: Zone, cut: f64) -> Color {
        if !self.is_hot(zone) {
            panel(rect, cut);
            if self.is_near(zone) {
                stroke(rect, AQUA, cut, 2.)
            }
            return TEXT;
        }
        self.board.gold = Some(zone);
        match self.room.hold_fraction().filter(|(z, _)| *z == zone) {
            Some((_, part)) => {
                fill(rect, rgb(0xa98a4c), cut);
                let _clip = clip(rect, cut);
                let width = rect.width * part;
                fill(Rect { width, ..rect }, GOLD, 0.);
                self.moves(rect);
            }
            None => fill(rect, GOLD, cut),
        }
        stroke(rect.inset(-5.), GOLD.alpha(0.55), cut + 3., 1.5);
        INK
    }
    /// A button with a word in its middle, or after a picture.
    pub(super) fn control(&mut self, name: &str, rect: Rect, zone: Zone, icon: Option<&str>) {
        let ink = self.ground(rect, zone, 9.);
        let style = bright(26).min(22);
        match icon {
            Some(icon) => {
                let on_gold = self.is_hot(zone);
                symbol(
                    icon,
                    r(rect.x + 18., rect.mid_y() - 13., 28, 26),
                    if on_gold { INK } else { BLUE },
                );
                label(
                    name,
                    r(rect.x + 58., rect.y, rect.width - 68., rect.height),
                    style,
                    ink,
                );
            }
            None => {
                label(name, rect.inset_by(10., 0.), style.center(), ink);
            }
        }
        self.zone(rect, zone, name);
    }
    /// A line with a name, and with a value between two arrows where it can be changed.
    pub(super) fn line_item(
        &mut self,
        rect: Rect,
        zone: Zone,
        name: &str,
        value: &str,
        arrows: Option<[Zone; 2]>,
    ) {
        let ink = self.ground(rect, zone, 7.);
        let hot = self.is_hot(zone);
        let held = self.room.needs_hold(zone);
        // A long value gets what a short name leaves.
        let left = rect.width - text_width(name, bright(27)) - 52.;
        let values = if held {
            self.hold_width()
        } else {
            (text_width(value, bright(25)) + 104.).min(left).max(340.)
        };
        let right = r(rect.max_x() - values, rect.y, values, rect.height);
        let wide = if value.is_empty() && !held {
            rect.width - 40.
        } else {
            rect.width - values - 30.
        };
        label(
            name,
            r(rect.x + 22., rect.y, wide, rect.height),
            bright(27).min(22),
            ink,
        );
        self.zone(rect, zone, format!("{name}  {value}"));
        if held {
            self.hold_tag(right, hot);
            return;
        }
        let quiet = if hot { INK } else { BLUE };
        let Some(sides) = arrows else {
            label(value, right.inset_by(22., 0.), bright(25).right(), quiet);
            return;
        };
        label(
            value,
            right.inset_by(46., 0.),
            bright(25).center().min(22),
            quiet,
        );
        for (side, zone) in [-1, 1].into_iter().zip(sides) {
            let x = if side < 0 {
                right.x
            } else {
                right.max_x() - 50.
            };
            let arrow = r(x, right.y, 50, right.height);
            chevron(side, arrow, if hot { INK } else { SECONDARY });
            let what = if side < 0 { "Previous" } else { "Next" };
            self.zone(arrow, zone, format!("{what} {name}"));
        }
    }
    /// As much as `hold_tag` needs. The rest is the name's.
    fn hold_width(&self) -> f64 {
        if self.room.keys {
            return text_width("Return", bright(24)) + 44.;
        }
        let sign = sign_width(&self.sign_of(Press::Yes, "").0);
        text_width("Hold", bright(24)) + sign + 50.
    }
    /// "Hold A", on what cannot be taken back.
    fn hold_tag(&self, rect: Rect, hot: bool) {
        let ink = if hot { INK } else { SECONDARY };
        let style = bright(24).right();
        if self.room.keys {
            let words = r(rect.x, rect.y, rect.width - 24., rect.height);
            label("Return", words, style, ink);
            return;
        }
        let (name, face) = self.sign_of(Press::Yes, "");
        let (words, sign) = hold_places(rect, sign_width(&name));
        label("Hold", words, style, ink);
        button_sign(&name, sign.x, rect.mid_y(), face);
    }

    /// The kind of controller whose buttons are named.
    fn kind(&self) -> Kind {
        self.room.live_pad().map_or(Kind::Xbox, Device::kind)
    }
    /// What is printed on a button, and its colour. Until somebody has a controller, an Xbox one's.
    pub(super) fn sign_of(&self, press: Press, key: &str) -> (String, Option<Color>) {
        if self.room.keys && !key.is_empty() {
            return (key.into(), None);
        }
        let kind = self.kind();
        let control = match press {
            Press::Yes => kind.confirm(),
            Press::Back => kind.cancel(),
            Press::West => Control::West,
            Press::North => Control::North,
            Press::Shoulders => return (shoulder_names(self.room.live_pad()), None),
            Press::Start => Control::Menu,
        };
        let family = kind.family();
        let name = match (family, self.room.live_pad()) {
            // Its letters are not known, so it is named by its place.
            (Family::Generic, Some(d)) => d.printed(control).unwrap_or("?"),
            _ => kind.glyph(control).map_or("?", |g| g.label),
        };
        let face = match (family, control) {
            (Family::Xbox, Control::South) => Some(rgb(0x2d9c53)),
            (Family::Xbox, Control::East) => Some(rgb(0xc93b3b)),
            (Family::Xbox, Control::West) => Some(rgb(0x2c6fd6)),
            (Family::Xbox, Control::North) => Some(rgb(0xe8b52a)),
            (Family::PlayStation, Control::South) => Some(rgb(0x3d6fc4)),
            (Family::PlayStation, Control::East) => Some(rgb(0xb63d4c)),
            (Family::PlayStation, Control::West) => Some(rgb(0xa8558f)),
            (Family::PlayStation, Control::North) => Some(rgb(0x2b8a72)),
            _ => None,
        };
        (name.into(), face)
    }
    /// The signs at the bottom of a page.
    pub(super) fn hints(&mut self, list: &[Hint]) {
        let mut x = LEFT;
        line(x, FOOT, WIDE);
        let mid = FOOT + 35.;
        for &(press, key, action) in list {
            if self.room.keys && key.is_empty() {
                continue;
            }
            let (name, face) = self.sign_of(press, key);
            if name == "?" {
                continue;
            }
            let w = if matches!(press, Press::Shoulders)
                && let Some((a, b)) = name.split_once(' ')
            {
                let first = self.choice_key(x, mid, a, None) + 8.;
                first + self.choice_key(x + first, mid, b, None)
            } else {
                self.choice_key(x, mid, &name, face)
            };
            let width = text_width(action, bright(27)).ceil() + 4.;
            let area = r(x, FOOT + 8., width + w + 20., 54);
            label(
                action,
                r(x + w + 12., FOOT + 12., width, 48),
                bright(27),
                TEXT,
            );
            if matches!(press, Press::Back) && self.room.page != ScreenPage::Match {
                if self.is_hot(Zone::Close) {
                    self.board.gold = Some(Zone::Close);
                    stroke(area.inset(-5.), GOLD, 9., 3.);
                } else if self.is_near(Zone::Close) {
                    stroke(area.inset(-5.), AQUA, 9., 2.);
                }
                self.zone(area, Zone::Close, action);
            }
            self.describe(area, format!("{name}: {action}"));
            x += width + w + 46.;
        }
    }
    pub(super) fn choice_key(&self, x: f64, y: f64, name: &str, face: Option<Color>) -> f64 {
        let tint = if name == "A" {
            GREEN
        } else {
            face.map_or(TEXT, Color::light)
        };
        if name == "Menu" {
            dot(x + 19., y, 38., TEXT);
            symbol("line.3.horizontal", r(x + 7., y - 12., 24, 24), INK);
            return 38.;
        }
        if face.is_some() && name.chars().count() == 1 {
            circle(r(x, y - 18., 36, 36), tint, 2.);
            label(name, r(x, y - 16., 36, 36), bright(25).center(), tint);
            return 36.;
        }
        let w = sign_width(name).max(50.);
        stroke(r(x, y - 17., w, 34), SECONDARY, 6., 1.5);
        label(name, r(x, y - 15., w, 34), bright(22).center(), tint);
        w
    }
    pub(super) fn choice_title(&mut self, title: &str, note: &str) {
        self.describe(r(LEFT, 28, 1230, 106), format!("{title}. {note}"));
        label(title, r(LEFT, 28, 1230, 64), heading(52).min(40), TEXT);
        label(note, r(LEFT, 94, 790, 38), bright(25).min(22), SECONDARY);
    }
    /// The footer carries the same Back action for mouse and controller.
    pub(super) fn top(&mut self, title: &str, note: &str) {
        self.describe(r(LEFT, 28, 1230, 106), format!("{title}. {note}"));
        label(title, r(LEFT, 28, 1230, 64), heading(52).min(40), TEXT);
        label(note, r(LEFT, 94, WIDE, 38), small(25).min(22), SECONDARY);
    }
    pub(super) fn pager(&mut self, x: f64, y: f64) {
        for (side, x, name) in [(-1, x, "Previous page"), (1, x + 62., "Next page")] {
            let rect = r(x, y, 54, 42);
            panel(rect, 5.);
            chevron(side, rect, BLUE);
            self.zone(rect, Zone::Page(side), name);
        }
    }
    pub(super) fn background(&self) {
        let f = self.frame;
        self.art.paint_backdrop("", f, || {
            fill(f, INK, 0.);
            self.image("backdrop", f, false);
            gradient(f, INK.alpha(0.42), INK.alpha(0.86));
        });
    }
    pub(super) fn paint(mut self) -> Board {
        let room = self.room;
        if room.in_game && !room.show_menu {
            self.loading();
            return self.board;
        }
        if matches!(room.page,ScreenPage::Chooser(f) if room.is_grid(f))
            && let Some(grid) = self.art.sheet(room, self.scale, true)
        {
            self.board = grid;
            self.map_grid(true);
            return self.board;
        }
        match (room.in_game, room.page) {
            (true, ScreenPage::Controls) => fill(self.frame, INK.alpha(0.94), 0.),
            (true, _) => fill(self.frame, INK.alpha(0.66), 0.),
            // It has the chosen map behind it.
            (false, ScreenPage::Connect) if room.listening() => {}
            (false, ScreenPage::Controls) if room.inspection.is_some() => {}
            (false, ScreenPage::Lobby | ScreenPage::Chooser(crate::MatchField::Mode)) => {}
            _ => self.background(),
        }
        match room.page {
            _ if room.in_game && !matches!(room.page, ScreenPage::Controls) => self.match_menu(),
            ScreenPage::Lobby => self.lobby(),
            ScreenPage::More => self.more(),
            ScreenPage::Opponents => self.opponents(),
            ScreenPage::Chooser(crate::MatchField::Mode) => self.modes(),
            ScreenPage::Chooser(f) if room.is_grid(f) => self.map_grid(false),
            ScreenPage::Chooser(crate::MatchField::Skulls) => self.skulls(),
            ScreenPage::Chooser(f) => self.picker(f),
            ScreenPage::Keyboard => self.keyboard(),
            ScreenPage::Controls if room.inspection.is_some() => self.inspection(),
            ScreenPage::Controls => self.controls(),
            ScreenPage::Settings => self.settings(),
            ScreenPage::Connect if room.listening() => self.lobby(),
            ScreenPage::Connect => self.connect(),
            ScreenPage::ChangePlaces => self.change_places(),
            ScreenPage::Setup => self.setup(),
            ScreenPage::Films => self.films(),
            ScreenPage::Match => self.match_menu(),
        }
        if room.in_game && room.away && matches!(room.page, ScreenPage::Controls) {
            let banner = "Halo is in the background  ·  Press any button to resume.";
            let style = bright(24).center().min(22);
            let w = (text_width(banner, style) + 48.).min(806.);
            let area = r(1326. - w, 36, w, 52);
            fill(area, INK.alpha(0.94), 9.);
            stroke(area, GOLD.alpha(0.6), 9., 1.);
            label(banner, area.inset_by(18., 0.), style, GOLD);
            self.describe(area, banner);
        }
        if room.away && !room.in_game {
            let button = room.live_pad().map_or("Menu", crate::PadLabels::menu_name);
            let banner = &format!("Hold {button} to bring Halo back to the front.");
            let style = bright(24).center().min(22);
            let w = text_width(banner, style) + 48.;
            let area = if room.page == ScreenPage::Lobby {
                r(278, 28, 532, 68)
            } else {
                r(768. - w / 2., 14, w, 52)
            };
            fill(area, INK, 9.);
            stroke(area, GOLD, 9., 1.);
            label(banner, area.inset_by(18., 0.), style, GOLD);
            self.describe(area, banner.as_str());
        }
        if room.page != ScreenPage::Lobby && !room.notice.is_empty() && room.now < room.notice_until
        {
            let style = bold(25).center().min(22);
            let w = (text_width(&room.notice, style) + 80.).clamp(530., WIDE);
            // Over the page's note, not over the line that it is about. A match's own menu and the first page have no note,
            // and beside that of the pictures there are the shelves.
            let y = match room.page {
                ScreenPage::Setup | ScreenPage::Match => FOOT - 66.,
                ScreenPage::Chooser(field) if room.is_grid(field) => 30.,
                _ => 92.,
            };
            let rect = r((BoardScale::WIDTH - w) * 0.5, y, w, 58);
            fill(rect, rgb(0x0a2235), 10.);
            stroke(rect, GOLD, 10., 1.5);
            self.describe(rect, &room.notice);
            label(&room.notice, rect.inset_by(20., 6.), style, TEXT);
        }
        self.board
    }
}

/// The two buttons that turn a page.
pub(super) fn shoulder_names(pad: Option<&Device>) -> String {
    let name = |button, usual| pad.and_then(|p| p.printed(button)).unwrap_or(usual);
    format!(
        "{} {}",
        name(Control::LeftShoulder, "LB"),
        name(Control::RightShoulder, "RB")
    )
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn numbered_screens_fit_the_party() {
        let rect = r(10, 10, 160, 90);
        for (n, positions) in [
            (1, &["Full screen"][..]),
            (2, &["Top", "Bottom"][..]),
            (3, &["Top", "Bottom left", "Bottom right"][..]),
            (
                4,
                &["Top left", "Top right", "Bottom left", "Bottom right"][..],
            ),
        ] {
            let mut area = 0.;
            let mut cells: Vec<Rect> = vec![];
            for (i, expected) in positions.iter().enumerate() {
                assert_eq!(split_place(n, i), Some(*expected));
                let b = split_cell(rect, n, i);
                assert!(
                    rect.contains(b.x, b.y)
                        && b.max_x() <= rect.max_x()
                        && b.max_y() <= rect.max_y()
                );
                assert!(cells.iter().all(|a| a.max_x() <= b.x
                    || b.max_x() <= a.x
                    || a.max_y() <= b.y
                    || b.max_y() <= a.y));
                cells.push(b);
                area += b.width * b.height;
            }
            assert_eq!(area, rect.width * rect.height);
            assert_eq!(split_place(n, n), None);
        }
        assert_eq!(split_place(0, 0), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_to_hold_stays_inside_its_line() {
        // The right end of a line of the match menu, as `line_item` gives it.
        let line = r(900, 540, 340, 64);
        for name in ["A", "×", "✕", "Cross", "Circle", "Right", "Bottom"] {
            let wide = sign_width(name);
            assert!(wide >= text_width(name, bold(22)) + 20., "{name}");
            let (words, sign) = hold_places(line, wide);
            assert_eq!(sign.width, wide);
            assert_eq!(sign.max_x(), line.max_x() - 22., "{name}");
            assert!(sign.y > line.y && sign.max_y() < line.max_y(), "{name}");
            assert_eq!(words.max_x(), sign.x - 8., "{name}");
            let hold = words.max_x() - text_width("Hold", bright(24));
            assert!(hold > line.x, "{name}");
        }
        assert_eq!(sign_width("A"), 38.);
        assert!(sign_width("Bottom") > 60.);
    }
}
