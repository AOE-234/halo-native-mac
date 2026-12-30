//! Reproduce the approved motion study. Never included in an app build.
use super::super::Board;
use super::*;
use std::path::Path;
pub fn prepare(art: &mut Artwork, folder: &Path) -> Result<(), String> {
    for name in [
        "xbox",
        "playstation",
        "switch_pro",
        "joycon1_pair",
        "xbox-ink",
        "ps-cut",
        "shade-ps-cut",
        "shade-xbox",
        "shade-switch_pro",
        "shade-joycon1_pair",
        "xbox_top",
        "switch_pro_top",
        "joycon1_rail_sync",
        "dualsense-red",
        "map-81",
        "map-155",
        "halo-8cb8ff",
        "halo-ff9a96",
        "halo-86f0ab",
        "halo-ffdd82",
        "halo-ffffff",
        "halo-76ee61",
        "halo-ff5548",
        "halo-38bbff",
        "halo-ffd553",
        "halo-61baff",
        "halo-ff89d1",
        "halo-55efce",
    ] {
        let path = folder
            .join(format!("{name}.png"))
            .canonicalize()
            .map_err(|e| e.to_string())?;
        art.names
            .insert(name.into(), path.to_string_lossy().into_owned());
    }
    for name in [
        "xbox",
        "playstation",
        "switch_pro",
        "joycon1_pair",
        "logo",
        "backdrop",
        "mode-slayer",
        "wide-map-81",
    ] {
        if art.image(name).is_none() {
            return Err(format!("Missing {name}"));
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Stage {
    party: Party,
    pub(super) cards: Cards,
    pub focus: Option<usize>,
    pub(super) test_age: usize,
    pub test: bool,
    pub start_requested: bool,
    pub change: isize,
}
impl Stage {
    pub fn step(&mut self, devices: &[Device]) {
        self.cards.frame += 1;
        self.party.update(
            devices,
            1. + self.cards.frame as f64 / 60.,
            false,
            true,
            true,
        );
        for (i, d) in devices.iter().enumerate() {
            let joined = self.party.seats.iter().any(|s| s.device.place == d.place);
            self.cards.devices[i].step(d, joined, 1, i);
        }
        self.cards.count = devices.len();
        self.cards.seats = self.joined();
        if self.test {
            self.test_age += 1;
        }
        self.change = 0;
        let p = &self.cards.devices[0];
        let pressed = |bit: u16| p.down[bit.trailing_zeros() as usize] == 1;
        if !p.joined || p.joined_age == 1 {
            return;
        }
        if self.test {
            if p.held_frames(B::EAST) == 48 {
                self.test = false;
                self.test_age = 0;
            }
        } else {
            if self
                .cards
                .devices
                .iter()
                .any(|who| who.joined && who.held_frames(B::START) == 1 && who.joined_age > 54)
            {
                self.start_requested = true;
            }
            if self
                .cards
                .devices
                .iter()
                .any(|who| who.joined_age > 1 && who.held_frames(B::LB) == 1)
            {
                self.change = -1;
            }
            if self
                .cards
                .devices
                .iter()
                .any(|who| who.joined_age > 1 && who.held_frames(B::RB) == 1)
            {
                self.change = 1;
            }
            if pressed(B::UP) {
                self.focus = Some(0);
            }
            if self.focus.is_some() && pressed(B::SOUTH) {
                self.test = true;
            }
        }
    }
    pub fn joined(&self) -> usize {
        self.party.connected()
    }
    pub fn draw(
        &self,
        art: &Artwork,
        plan: &MatchPlan,
        selected: Option<usize>,
        width: f64,
    ) -> Result<(), String> {
        let board = art.frame(width, width * 9. / 16., |art, scale| {
            let f = scale.frame;
            let backdrop = || {
                fill(f, INK, 0.);
                art.paint_image("backdrop", f, false, 1., 0.5);
                gradient(f, INK.alpha(0.24), INK.alpha(0.75));
            };
            let progress = if self.test {
                (self.test_age as f64 / 12.).min(1.)
            } else {
                1.
            };
            let travel = progress * progress * (3. - 2. * progress);
            if selected.is_none() || travel < 1. {
                art.paint_backdrop(&plan.key(), f, || {
                    backdrop();
                    super::super::lobby::header(art, plan, 133.);
                    choice(art, plan);
                });
                self.cards.players(art, selected, self.focus);
                if self.joined() > 0 {
                    self.footer();
                }
            }
            if let Some(i) = selected {
                let diagram = settings::Diagram {
                    cards: &self.cards,
                    plan,
                    classic: plan.options.pads[i].classic_scope,
                };
                // The shell keeps moving while the two sets of labels trade places.
                alpha(2. * travel, backdrop);
                alpha(2. * travel - 1., || diagram.settings(art, i, plan));
                let from = self
                    .cards
                    .pad_area(i, if self.party.latest.len() > 2 { 1. } else { 0. });
                let area = tween(from, settings::HERO, travel);
                let e = &self.cards.devices[i];
                rig(e.device.kind()).paint(art, e, area);
                // Draw the diagram on top only once the shell has reached its destination.
                if travel > 0.75 {
                    alpha((travel - 0.75) * 4., || diagram.diagram(i));
                }
            }
            Board::default()
        });
        if !board.cut.is_empty() || board.smallest < SMALLEST {
            return Err(format!("{board:?}"));
        }
        Ok(())
    }

    fn footer(&self) {
        let age = self.cards.devices[0].joined_age as f64;
        let t = ease(age / 14.4);
        let _save = clip(r(0, 775, 1536, 125), 0.);
        let move_up = NSAffineTransform::transform();
        move_up.translateXBy_yBy(0., 20. * (1. - t));
        move_up.concat();
        alpha(t, || {
            line(48., 788., 1440.);
            for (x, key, bit) in [(48, "LB", B::LB), (106, "RB", B::RB)] {
                let cap = r(x, 815, 50, 34);
                let owner = self
                    .cards
                    .devices
                    .iter()
                    .filter(|e| e.joined)
                    .max_by(|a, b| a.power(bit).total_cmp(&b.power(bit)));
                let lit = owner.map_or(0., |e| e.power(bit));
                let tint = owner.map_or(BLUE, |e| rgb(e.light()));
                fill(cap, tint.alpha(lit), 6.);
                stroke(cap, SECONDARY, 6., 1.5);
                label(
                    key,
                    r(x, 817, 50, 34),
                    bright(22).center(),
                    if lit > 0.5 { INK } else { TEXT },
                );
            }
            label("Game", r(170, 809, 135, 52), bright(27), TEXT);
            circle(r(320, 814, 36, 36), GREEN, 2.);
            label("A", r(320, 816, 36, 36), bright(25).center(), GREEN);
            label(
                if self.focus.is_some() {
                    "Controls"
                } else {
                    "Select"
                },
                r(370, 809, 224, 52),
                bright(27),
                TEXT,
            );
            let more = r(750, 802, 258, 64);
            fill(more, TILE, 10.);
            stroke(more, LINE, 10., 1.);
            symbol("ellipsis", r(764, 819, 34, 30), BLUE);
            label(
                "Match setup",
                r(815, 809, 180, 50),
                heading(29).min(22),
                TEXT,
            );
            let play = r(1032, 802, 456, 64);
            fill(play, if self.focus.is_some() { TILE } else { GOLD }, 12.);
            let ink = if self.focus.is_some() { TEXT } else { INK };
            dot(1188., 834., 38., ink);
            symbol(
                "line.3.horizontal",
                r(1174, 820, 28, 28),
                if self.focus.is_some() { INK } else { GOLD },
            );
            label("PLAY", r(1228, 806, 190, 64), bright(38).spaced(1.6), ink);
        });
    }
}
fn choice(art: &Artwork, p: &MatchPlan) {
    let mode = r(48, 298, 616, 181);
    {
        let _clip = clip(mode, 14.);
        gradient(mode, rgb(0x1b5c93), rgb(0x0f3458));
        fill(
            r(mode.x, mode.y, mode.width, 1.25),
            rgb(0x7cc4f5).alpha(0.60),
            0.,
        );
        art.paint_image("mode-slayer", r(76, 328, 118, 118), true, 1., 0.5);
        label(
            &p.mode().name,
            r(214, 288, 384, 130),
            heading(142).min(68),
            TEXT,
        );
        label(
            if p.game().id == "halo3" {
                "Free for all  ·  25 points"
            } else {
                "25 points  ·  12 min"
            },
            r(222, 421, 396, 48),
            bright(29),
            TEXT.alpha(0.85),
        );
        symbol("chevron.right", r(603, 371, 32, 34), BLUE);
    }
    stroke(mode, LINE, 14., 1.);
    let map = r(48, 495, 616, 273);
    {
        let _clip = clip(map, 14.);
        art.paint_image(&p.key(), map, false, 1., 0.48);
        gradient(r(48, 609, 616, 159), INK.alpha(0.), INK.alpha(0.91));
        label(&p.level().name, r(77, 658, 510, 96), heading(74), TEXT);
        symbol("chevron.right", r(603, 689, 32, 34), TEXT);
    }
    stroke(map, LINE, 14., 1.);
}
