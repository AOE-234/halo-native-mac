//! Controller test: all taps stay here until the settings or exit hold finishes.
use super::*;
use hn_input::Control;
pub(super) const HERO: Rect = Rect::new(502., 310., 532., 360.);
use super::super::draw::{Canvas, panel};
use crate::{PadLabels, Zone};
/// On-foot layout before Seat::route exchanges the player's physical controls.
/// Keep the caption on the key through the shoulder and scope animations.
#[derive(Debug, PartialEq)]
struct OnFoot {
    lb: &'static str,
    rb: &'static str,
    x: &'static str,
    b: &'static str,
    left_click: &'static str,
    arrows: bool,
}
fn on_foot(game: &str) -> OnFoot {
    let standard = OnFoot {
        lb: "Switch grenade",
        rb: "Reload / Pick up",
        x: "Equipment",
        b: "Melee",
        left_click: "crouch",
        arrows: false,
    };
    // With a blank host profile these engines use BaseGamepadMapping. Classic
    // Halo 2 instead gets its explicit action table from hn-h2. See controller-buttons.md.
    let reload_x = OnFoot {
        rb: "Melee",
        x: "Reload / Pick up",
        b: "Switch grenade",
        ..standard
    };
    match game {
        "halo1" => OnFoot {
            lb: "Flashlight",
            ..reload_x
        },
        "halo2" => OnFoot {
            lb: "",
            x: "Flashlight",
            arrows: true,
            ..standard
        },
        "groundhog" => OnFoot {
            lb: "Equipment",
            b: "Crouch",
            left_click: "sprint",
            ..reload_x
        },
        "halo3odst" => OnFoot {
            x: "Night vision",
            ..standard
        },
        "haloreach" => OnFoot {
            lb: "Ability",
            ..reload_x
        },
        "halo4" => OnFoot {
            lb: "Ability",
            b: "Crouch",
            left_click: "sprint",
            arrows: true,
            ..reload_x
        },
        _ => standard,
    }
}
const fn scope_pair(classic: bool) -> (&'static str, &'static str) {
    if classic {
        ("Throw grenade", "Scope")
    } else {
        ("Scope", "Throw grenade")
    }
}
const fn axes(swapped: bool) -> (&'static str, &'static str) {
    if swapped {
        ("Look", "Move")
    } else {
        ("Move", "Look")
    }
}
fn bindings(plan: &MatchPlan, device: &Device, seat: usize) -> Vec<(&'static str, String)> {
    use Control::*;
    let style = &plan.options.pads[seat];
    let p = on_foot(&plan.game().id);
    let (lt, lb, rt, rb) = if style.swap_shoulders {
        (LeftShoulder, LeftTrigger, RightShoulder, RightTrigger)
    } else {
        (LeftTrigger, LeftShoulder, RightTrigger, RightShoulder)
    };
    let (scope, grenade) = if style.classic_scope {
        (RightStick, lt)
    } else {
        (lt, RightStick)
    };
    let mut rows = Vec::with_capacity(12);
    for (action, button) in [
        ("Fire", rt),
        ("Scope", scope),
        ("Throw grenade", grenade),
        (p.rb, rb),
        (p.x, West),
        ("Jump", South),
        (p.b, East),
        ("Swap weapon", North),
        (p.lb, lb),
        (
            if p.left_click == "sprint" {
                "Sprint"
            } else {
                "Crouch"
            },
            LeftStick,
        ),
        ("Scores", View),
    ] {
        if !action.is_empty()
            && let Some(label) = device
                .printed(button)
                .map(str::to_owned)
                .or_else(|| device.stand_in(button, lt))
        {
            rows.push((action, label));
        }
    }
    if p.arrows {
        rows.insert(3.min(rows.len()), ("Switch grenade", "←  →".into()));
    }
    rows
}

pub(super) struct Diagram<'a> {
    pub cards: &'a Cards,
    pub plan: &'a MatchPlan,
    pub classic: bool,
}
impl Canvas<'_> {
    pub(in crate::ui) fn match_buttons(&mut self) {
        let room = self.room;
        let i = room.seat.min(3);
        let Some(seat) = room.party.seats.get(i) else {
            return;
        };
        let title = format!("{} buttons", room.plan.game().short);
        let area = r(868, 434, 620, 366);
        panel(area, 10.);
        self.describe(area, &title);
        label(title, r(888, 441, 580, 49), heading(34).min(24), TEXT);
        let rows = bindings(&room.plan, &seat.device, i);
        let count = rows.len().div_ceil(2);
        for (row, (action, key)) in rows.into_iter().enumerate() {
            let x = 886. + (row / count) as f64 * 301.;
            let y = 494. + (row % count) as f64 * 49.;
            if row % count > 0 {
                line(x, y, 280.);
            }
            let w = (text_width(&key, bright(24)) + 12.).clamp(53., 112.);
            label(&key, r(x, y, w, 49), bright(24).min(22), BLUE);
            label(
                action,
                r(x + w + 6., y, 281. - w, 49),
                bright(25).min(22),
                TEXT,
            );
            self.describe(r(x, y, 287, 49), format!("{key}. {action}."));
        }
    }
    pub(in crate::ui) fn inspection(&mut self) {
        let room = self.room;
        let Some(i) = room.inspection.as_ref() else {
            return;
        };
        let seat = room.seat.min(3);
        let picture = Diagram {
            cards: &room.cards,
            plan: &room.plan,
            classic: room.plan.options.pads[seat].classic_scope,
        };
        let t = ((room.now - i.opened) / 0.2).clamp(0., 1.);
        let travel = t * t * (3. - 2. * t);
        if travel < 0.5 && !self.art.still_room(room, self.scale) {
            let mut back = Canvas::new(room, self.art, self.scale);
            back.hot = None;
            back.lobby();
        }
        fade(2. * travel, || {
            self.art.paint_backdrop("controls", self.frame, || {
                fill(self.frame, INK, 0.);
                self.art.paint_image("backdrop", self.frame, false, 1., 0.5);
                gradient(self.frame, INK.alpha(0.24), INK.alpha(0.75));
            });
        });
        fade(2. * travel - 1., || {
            picture.settings(self.art, seat, &room.plan)
        });
        let from = room
            .cards
            .pad_area(seat, if room.cards.count > 2 { 1. } else { 0. });
        let e = &room.cards.devices[seat];
        if !self.art.layered {
            rig(e.device.kind()).paint(self.art, e, tween(from, HERO, travel));
        }
        if !self.art.layered {
            fade(4. * travel - 3., || picture.diagram(seat));
        }
        for n in 0..room.party.seats.len() {
            self.zone(
                r(48. + 320. * n as f64, 136, 304, 76),
                Zone::Tab(n),
                room.called(n),
            );
        }
        if room.party.seats.len() < 4 {
            self.zone(
                r(48. + 320. * room.party.seats.len() as f64, 136, 300, 76),
                Zone::Connect,
                "Connect",
            );
        }
        self.zone(r(48, 770, 359, 88), Zone::InspectSettings, "Edit controls");
        self.zone(r(1240, 770, 236, 88), Zone::Close, "Back");
        self.describe(
            HERO,
            format!(
                "{}, {}. Test buttons. Hold {} for edit controls. Hold {} to leave.",
                room.called(seat),
                e.name(),
                e.device.menu_name(),
                e.device.cancel_name()
            ),
        );
    }
}
impl Diagram<'_> {
    fn joined(&self) -> usize {
        self.cards.joined()
    }
    pub(super) fn settings(&self, art: &Artwork, which: usize, plan: &MatchPlan) {
        let e = &self.cards.devices[which];

        let c = rgb(e.light());
        label("Controls", r(48, 26, 410, 80), heading(62), TEXT);
        label(
            &plan.game().short,
            r(1120, 36, 368, 60),
            heading(36).right(),
            BLUE,
        );
        line(48., 114., 1440.);
        for (i, player) in self.cards.devices.iter().take(self.joined()).enumerate() {
            let x = 48. + 320. * i as f64;
            let tile = r(x, 136, 304, 76);
            let active = i == which;
            fill(tile, if active { c.alpha(0.22) } else { TILE }, 10.);
            stroke(
                tile,
                if active { c } else { LINE },
                10.,
                if active { 2. } else { 1. },
            );
            let ink = if active { TEXT } else { SECONDARY };
            let key = if player.device.kind() == Kind::DualSense && i == 1 {
                "dualsense-red"
            } else {
                rig(player.device.kind()).asset
            };
            art.paint_image(key, r(x + 10., 146, 82, 56), true, 1., 0.5);
            label(
                format!("P{}", i + 1),
                r(x + 101., 138, 53, 72),
                heading(35),
                ink,
            );
            plate_name(
                self.cards.names[i]
                    .as_deref()
                    .unwrap_or_else(|| player.name()),
                r(x + 158., 141, 141, 72),
                bright(26).min(22),
                ink,
            );
        }
        let x = 58. + 320. * self.joined() as f64;
        if self.joined() < 4 {
            symbol("plus.circle", r(x, 156, 36, 36), BLUE);
            label("Connect", r(x + 48., 146, 215, 62), bright(26), TEXT);
        }
        if let Some(Charge { percent, .. }) = e.device.battery {
            stroke(r(1328, 158, 64, 31), SECONDARY, 3., 2.5);
            fill(r(1395, 167, 5, 13), SECONDARY, 1.);
            fill(r(1333, 163, 54. * f64::from(percent) / 100., 21), GREEN, 0.);
            label(
                format!("{percent}%"),
                r(1406, 144, 82, 66),
                bright(28).right(),
                TEXT,
            );
        }
        line(48., 742., 1440.);
        self.row(e);
    }
    pub(super) fn diagram(&self, which: usize) {
        let area = HERO;
        let e = &self.cards.devices[which];
        let sony = matches!(
            e.device.kind(),
            Kind::DualSense | Kind::DualShock3 | Kind::DualShock4
        );
        let photo = rig(e.device.kind());
        let c = rgb(e.light());
        let k = e.device.kind();
        let pad = e.device.pad;
        let style = &self.plan.options.pads[which];
        let swap = style.swap_shoulders;
        let key = |b| e.device.printed(b).unwrap_or("");
        let OnFoot {
            lb,
            rb,
            x: west,
            b: east,
            left_click,
            arrows,
        } = on_foot(&self.plan.game().id);
        let held = |bit| pad.buttons & bit != 0;
        let trigger = if swap {
            Control::LeftShoulder
        } else {
            Control::LeftTrigger
        };
        let stand_in = |control| e.device.stand_in(control, trigger);
        if arrows {
            label(
                "←  →   Switch grenade",
                r(32, 539, 347, 44),
                bright(24).right(),
                if held(B::LEFT | B::RIGHT) {
                    c
                } else {
                    SECONDARY
                },
            );
        }
        let scope_down = if swap {
            held(B::LB)
        } else {
            pad.left_trigger > 0
        };
        let left_blank = |y: f64, swapped: bool| if swapped { y == 284. } else { y == 386. };
        let tip = |left: bool, y: f64, name: &str, key: &str, lit: bool, at: Option<(f64, f64)>| {
            if key.is_empty()
                || name.is_empty() && ((left_blank(y, swap) && lb.is_empty()) || !left && y < 400.)
            {
                return;
            }
            let tint = if lit { c } else { TEXT.alpha(0.38) };
            if let Some(at) = at {
                let end = photo.point(area, at);
                let x = if left { 404. } else { 1132. };
                let dir = if left { 1. } else { -1. };
                let bend = x + dir * 36.;
                let path = [
                    (x, y),
                    (bend, y),
                    (
                        bend + dir * (y - end.1).abs().min((bend - end.0).abs() * 0.7),
                        end.1,
                    ),
                    end,
                ];
                wire(&path, INK.alpha(0.5), 4.);
                wire(&path, tint, if lit { 2.7 } else { 1.6 });
                dot(end.0, end.1, 12., INK);
                dot(end.0, end.1, 8., if lit { c } else { SECONDARY });
            }
            let (key_x, word_x) = if left { (334., 48.) } else { (1202., 1260.) };
            let style = bright(29).min(24);
            let style = if left { style.right() } else { style };
            label(
                name,
                r(word_x, y - 21., 228, 48),
                style,
                if lit { c } else { TEXT },
            );
            let glyph = if lit { INK } else { BLUE };
            if key.chars().count() == 1 {
                dot(key_x, y, 36., if lit { c } else { INK });
                circle(
                    r(key_x - 18., y - 18., 36, 36),
                    if lit { TEXT } else { BLUE },
                    1.5,
                );
                label(
                    key,
                    r(key_x - 21., y - 21., 42, 42),
                    bold(23).center(),
                    glyph,
                );
            } else {
                let cap = r(key_x - 46., y - 20., 92, 40);
                fill(cap, if lit { c } else { INK.alpha(0.56) }, 7.);
                stroke(cap, if lit { TEXT } else { LINE }, 7., 1.);
                if key == "Menu" || key == "Options" || key == "Start" {
                    symbol("line.3.horizontal", cap.inset(6.), glyph);
                } else if key == "View" {
                    symbol("square.on.square", cap.inset(6.), glyph);
                } else {
                    label(key, cap.inset_by(1., 0.), bold(23).center().min(22), glyph);
                }
            }
        };
        let classic = self.classic;
        let (left, right) = scope_pair(classic);
        label(
            left,
            r(48, if swap { 365. } else { 263. }, 228, 48),
            bright(29).min(24).right(),
            if scope_down { c } else { TEXT },
        );
        label(
            right,
            r(1260, 663., 228, 46),
            bright(29).min(25),
            if held(B::RIGHT_CLICK) { c } else { TEXT },
        );
        tip(
            true,
            284.,
            if swap { lb } else { "" },
            key(Control::LeftTrigger),
            pad.left_trigger > 0,
            Some(photo.trigger_pin(false, pad.left_trigger)),
        );
        if !classic && !swap {
            label(
                "Sniper: ↑ zoom more",
                r(47, 305, 331, 46),
                bright(23).right(),
                if held(B::UP) && pad.left_trigger > 40 {
                    c
                } else {
                    SECONDARY
                },
            );
        }
        tip(
            true,
            386.,
            if swap { "" } else { lb },
            key(Control::LeftShoulder),
            held(B::LB),
            Some(if sony { (119., 28.) } else { (169., 32.) }),
        );
        let ly = if sony && !arrows { 506. } else { 454. };
        tip(
            true,
            ly,
            axes(style.swap_sticks).0,
            "L stick",
            pad.left_x != 0 || pad.left_y != 0,
            Some(photo.stick_pin(0)),
        );
        label(
            format!(
                "{}: {left_click}",
                stand_in(Control::LeftStick).as_deref().unwrap_or("Click")
            ),
            r(40, ly + 24., 337, 40),
            bright(24).right().min(22),
            if held(B::LEFT_CLICK) { c } else { SECONDARY },
        );
        tip(
            true,
            618.,
            "Scores",
            key(Control::View),
            held(B::VIEW),
            None,
        );
        tip(
            true,
            683.,
            "Pause",
            key(Control::Menu),
            held(B::START),
            None,
        );
        tip(
            false,
            284.,
            if swap { rb } else { "Fire" },
            key(Control::RightTrigger),
            pad.right_trigger > 0,
            Some(photo.trigger_pin(true, pad.right_trigger)),
        );
        tip(
            false,
            351.,
            if swap { "Fire" } else { rb },
            key(Control::RightShoulder),
            held(B::RB),
            Some(if sony { (795., 28.) } else { (745., 32.) }),
        );
        for (key, y, name, bit) in [
            (Control::North, 414., "Swap weapon", B::NORTH),
            (Control::East, 468., east, B::EAST),
            (Control::South, 522., "Jump", B::SOUTH),
            (Control::West, 576., west, B::WEST),
        ] {
            tip(
                false,
                y,
                name,
                k.glyph(key).map_or("", |g| g.label),
                held(bit),
                None,
            );
        }
        tip(
            false,
            641.,
            axes(style.swap_sticks).1,
            "R stick",
            pad.right_x != 0 || pad.right_y != 0,
            Some(photo.stick_pin(1)),
        );
        label(
            stand_in(Control::RightStick).as_deref().unwrap_or("Click"),
            r(1156, 664, 92, 42),
            bright(24).center(),
            SECONDARY,
        );
    }
    fn row(&self, e: &Echo) {
        let setting = e.device.menu_name();
        let exit = e.device.cancel_name();
        for (x, key, name, n) in [
            (48., setting, "Edit controls", e.held_frames(B::START)),
            (1240., exit, "Back", e.held_frames(e.device.cancel())),
        ] {
            let fraction = (f64::from(n) / 48.).min(1.);
            let x = x + 38.;
            circle(r(x - 32., 782, 64, 64), LINE, 4.);
            if fraction > 0. {
                let path = NSBezierPath::bezierPath();
                path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                    NSPoint::new(x, 814.),
                    32.,
                    -90.,
                    360. * fraction - 90.,
                    false,
                );
                GOLD.native().setStroke();
                path.setLineWidth(5.);
                path.stroke();
            }
            if key == "Menu" || key == "Options" || key == "Start" {
                symbol("line.3.horizontal", r(x - 18., 796, 36, 36), TEXT);
            } else {
                label(
                    key,
                    r(x - 36., 791, 72, 46),
                    bold(28).center().min(22),
                    TEXT,
                );
            }
            label("Hold", r(x + 50., 772, 184, 42), bright(22), SECONDARY);
            label(name, r(x + 50., 805, 270, 46), heading(34), TEXT);
        }
        label(
            "Test buttons",
            r(550, 779, 436, 70),
            heading(40).center(),
            TEXT,
        );
    }
}

#[cfg(test)]
#[test]
fn the_diagram_matches_the_seven_on_foot_layouts_and_the_live_router() {
    use crate::{ENGINES, PadStyle, Seat};
    let table = include_str!("../../../../../docs/controller-buttons.md");
    for game in ENGINES {
        let mut rows = table
            .lines()
            .filter(|line| line.starts_with(&format!("| {game} |")));
        let fields: Vec<_> = rows
            .next()
            .expect("missing layout")
            .split('|')
            .map(str::trim)
            .collect();
        assert!(rows.next().is_none());
        let p = on_foot(game);
        // The table uses the engine terminology. Only the displayed labels change.
        let fields: Vec<_> = fields
            .into_iter()
            .map(|s| match s {
                "Reload, pick up" => "Reload / Pick up",
                "Grenade type" => "Switch grenade",
                "Armor ability" => "Ability",
                "VISR" => "Night vision",
                "sprint if enabled" => "sprint",
                other => other,
            })
            .collect();
        assert_eq!(
            fields[2..8],
            [
                p.lb,
                p.rb,
                p.x,
                p.b,
                p.left_click,
                if p.arrows { "yes" } else { "no" }
            ],
            "{game}"
        );
    }
    for i in 0..8 {
        let style = PadStyle {
            swap_sticks: i & 1 != 0,
            swap_shoulders: i & 2 != 0,
            classic_scope: i & 4 != 0,
            ..Default::default()
        };
        let mut seat = Seat::new(Device {
            kind: Some(Kind::Xbox),
            ..Device::default()
        });
        seat.route(&style, 0.);
        let pad = &mut seat.device.pad;
        pad.left_x = 19000;
        if style.swap_shoulders {
            pad.buttons = B::LB | B::RB;
        } else {
            pad.left_trigger = 255;
            pad.right_trigger = 255;
        }
        let routed = seat.route(&style, 0.1);
        assert_eq!(routed.right_trigger, 255);
        assert_eq!(routed.left_x > 0, axes(style.swap_sticks).0 == "Move");
        assert_eq!(routed.right_x > 0, axes(style.swap_sticks).0 == "Look");
        assert_eq!(
            routed.buttons & B::RIGHT_CLICK != 0,
            scope_pair(style.classic_scope).0 == "Scope"
        );
        assert_eq!(
            routed.left_trigger == 255,
            scope_pair(style.classic_scope).1 == "Scope"
        );
    }
}
