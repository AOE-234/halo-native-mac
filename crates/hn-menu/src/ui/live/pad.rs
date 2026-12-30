//! Locations are in the original photographs, before display scaling. Each moving
//! cap uses the actual pixels of that controller, clipped independently of the shell.
use super::*;
use crate::Control as B;
use objc2_app_kit::{NSAffineTransformNSAppKitAdditions, NSBezierPath, NSLineJoinStyle};
use objc2_foundation::{NSAffineTransform, NSPoint};
type Point = (f64, f64);
pub(super) struct Rig {
    pub asset: &'static str,
    pub(super) size: Point,
    pub(super) sticks: [Point; 2],
    pub(super) radius: f64,
    face: Point,
    spacing: f64,
    cross: Point,
    middle: [Point; 2],
    shoulders: [f64; 2],
}
pub(super) const XBOX: Rig = Rig {
    asset: "xbox",
    size: (914., 618.),
    sticks: [(217., 175.), (580., 317.)],
    radius: 54.,
    face: (697., 177.),
    spacing: 62.,
    cross: (333., 325.),
    middle: [(388., 174.), (526., 174.)],
    shoulders: [217., 697.],
};
pub(super) const PS: Rig = Rig {
    asset: "ps-cut",
    size: (914., 602.),
    sticks: [(309., 296.), (603., 296.)],
    radius: 54.,
    face: (744., 171.),
    spacing: 66.,
    cross: (170., 171.),
    middle: [(241., 73.), (674., 73.)],
    shoulders: [166., 748.],
};
const PRO: Rig = Rig {
    asset: "switch_pro",
    size: (982., 680.),
    sticks: [(212., 209.), (624., 350.)],
    radius: 60.,
    face: (758., 211.),
    spacing: 74.,
    cross: (335., 349.),
    middle: [(364., 135.), (617., 135.)],
    shoulders: [220., 762.],
};
const JOY: Rig = Rig {
    asset: "joycon1_pair",
    size: (661., 817.),
    sticks: [(141., 214.), (519., 438.)],
    radius: 63.,
    face: (519., 212.),
    spacing: 61.,
    cross: (141., 438.),
    middle: [(222., 88.), (439., 88.)],
    shoulders: [123., 538.],
};

pub(super) fn rig(kind: Kind) -> &'static Rig {
    match kind {
        Kind::DualSense | Kind::DualShock4 | Kind::DualShock3 => &PS,
        Kind::SwitchPro | Kind::Switch2Pro => &PRO,
        Kind::JoyCons | Kind::JoyCons2 => &JOY,
        _ => &XBOX,
    }
}

pub(super) fn wire(points: &[Point], c: Color, width: f64) {
    let path = NSBezierPath::bezierPath();
    for (i, &(x, y)) in points.iter().enumerate() {
        let pt = NSPoint::new(x, y);
        if i == 0 {
            path.moveToPoint(pt)
        } else {
            path.lineToPoint(pt)
        }
    }
    path.setLineJoinStyle(NSLineJoinStyle::Round);
    path.setLineWidth(width);
    c.native().setStroke();
    path.stroke();
}
pub(super) fn halo(art: &Artwork, x: f64, y: f64, radius: f64, code: u32, strength: f64) {
    if strength > 0. {
        let size = radius * 5.;
        art.paint_image(
            &format!("halo-{code:06x}"),
            r(x - size / 2., y - size / 2., size, size),
            true,
            strength,
            0.5,
        );
    }
}
pub(super) fn rim(x: f64, y: f64, radius: f64, c: Color, w: f64) {
    circle(r(x - radius, y - radius, 2. * radius, 2. * radius), c, w);
}

impl Rig {
    pub fn bounds(&self, area: Rect) -> Rect {
        let (w, h) = self.size;
        let k = (area.width / w).min(area.height / h);
        r(
            area.mid_x() - k * w / 2.,
            area.mid_y() - k * h / 2.,
            w * k,
            h * k,
        )
    }
    pub fn point(&self, area: Rect, (x, y): Point) -> Point {
        let b = self.bounds(area);
        (
            b.x + x * b.width / self.size.0,
            b.y + y * b.height / self.size.1,
        )
    }
    pub(super) fn shell(&self, art: &Artwork, dx: f64, dy: f64) {
        art.paint_image(
            self.asset,
            r(dx, dy, self.size.0, self.size.1),
            true,
            1.,
            0.5,
        )
    }
    pub fn join_point(&self, area: Rect, key: u16) -> Point {
        let (x, y) = self.face;
        let s = self.spacing;
        self.point(
            area,
            match key {
                B::SOUTH => (x, y + s),
                B::NORTH => (x, y - s),
                B::WEST => (x - s, y),
                B::EAST => (x + s, y),
                B::LEFT_CLICK => self.sticks[0],
                B::RIGHT_CLICK => self.sticks[1],
                B::LEFT | B::RIGHT | B::UP | B::DOWN => self.cross,
                B::LB => (self.shoulders[0], 10.),
                B::RB => (self.shoulders[1], 10.),
                B::START => self.middle[1],
                _ => (self.size.0 * 0.5, self.size.1 * 0.5),
            },
        )
    }
    fn stick(&self, art: &Artwork, at: Point, travel: Point, click: f64, code: u32) {
        let (x, y) = at;
        let (dx, dy) = travel;
        let reach = dx.hypot(dy);
        if reach < 0.01 && click == 0. {
            return;
        }
        let radius = self.radius;
        let gain = radius * 0.45 / reach.max(0.70);
        let (tx, ty) = (x + dx * gain, y - dy * gain);
        let blue = rgb(code);
        let light = (reach * 1.4).min(1.).max(click);
        halo(art, x, y, radius * 1.25, code, 0.86 * light);
        dot(x, y, radius * 2.19, rgb(0x090f18));
        rim(x, y, radius * 1.13, blue.alpha(light), 5.);
        {
            let _save = clip(r(x - 120., y - 120., 240, 240), 0.);
            shadow(INK.alpha(0.8), 14., 6.);
            dot(tx - dx * 13., ty + dy * 13., radius * 2.1, INK.alpha(0.84));
        }
        let cap = radius * (1. - click * 0.09);
        {
            let _clip = clip(r(tx - cap, ty - cap, 2. * cap, 2. * cap), 0.);
            oval(tx, ty, cap);
            self.shell(art, tx - x, ty - y);
        }
        rim(tx, ty, cap, blue.alpha(light), 4.);
        dot(tx, ty, cap * 1.58, blue.alpha(0.18 * light + 0.44 * click));
    }
    pub(super) fn pressing(&self, art: &Artwork, p: &Echo, size: f64) {
        use hn_input::Control::*;
        let face_colors = match p.device.kind() {
            Kind::DualSense | Kind::DualShock4 | Kind::DualShock3 => {
                [0x61baff, 0xff5548, 0xff89d1, 0x55efce]
            }
            Kind::Xbox => [0x76ee61, 0xff5548, 0x38bbff, 0xffd553],
            _ => [p.light(); 4],
        };
        for (i, (key, bit, dx, dy)) in [
            (South, B::SOUTH, 0., 1.),
            (East, B::EAST, 1., 0.),
            (West, B::WEST, -1., 0.),
            (North, B::NORTH, 0., -1.),
        ]
        .into_iter()
        .enumerate()
        {
            let t = p.power(bit);
            if t < 0.01 {
                continue;
            }
            let sony = self.asset == "ps-cut";
            let switch = matches!(
                p.device.kind(),
                Kind::SwitchPro | Kind::Switch2Pro | Kind::JoyCons | Kind::JoyCons2
            );
            let c = rgb(if sony {
                [0x3f7be0, 0xe0453c, 0xd6489a, 0x12a67c][i]
            } else if switch {
                0xf4f8ff
            } else {
                face_colors[i]
            });
            let (x, y) = (
                self.face.0 + dx * self.spacing,
                self.face.1 + dy * self.spacing + 3. * t,
            );
            let rad = match p.device.kind() {
                Kind::Xbox => 33.,
                Kind::SwitchPro | Kind::Switch2Pro => 37.,
                _ => 30.,
            };
            let compact = ((0.37 - size) / 0.12).clamp(0., 1.);
            let scale = 1. + t * (0.10 + 0.30 * compact + (0.08 + 0.02 * compact) * p.strike(bit));
            // Keep a hairline gap when two neighboring buttons go down together.
            let radius = (rad * scale).min(self.spacing * 0.692);
            let scale = radius / rad;
            halo(
                art,
                x,
                y,
                radius * (1.25 + 0.30 * compact),
                if switch { 0xffffff } else { face_colors[i] },
                0.95 * t,
            );
            {
                let _cap = clip(r(x - radius, y - radius, radius * 2., radius * 2.), 0.);
                oval(x, y, radius);
                let transform = NSAffineTransform::transform();
                transform.translateXBy_yBy(x, y);
                transform.scaleBy(scale);
                transform.translateXBy_yBy(-x, -y + 3. * t);
                transform.concat();
                self.shell(art, 0., 0.);
                if sony || switch {
                    dot(x, y, 2. * rad, c.alpha(t));
                } else {
                    gradient(
                        r(x - rad, y - rad, 2. * rad, 2. * rad),
                        c.alpha(0.40 * t),
                        c.alpha(0.84 * t),
                    );
                }
                if p.device.kind() == Kind::Xbox {
                    art.paint_image("xbox-ink", r(0, 0, 914, 618), true, t, 0.5);
                }
            }
            let ring = if sony || switch { rgb(0x10131a) } else { TEXT };
            let thickness = if sony || switch { 1.67 / size } else { 4. };
            rim(x, y, radius - thickness / 2., ring.alpha(t), thickness);
            let ink = if switch { rgb(0x10131a) } else { TEXT }.alpha(t);
            let _glyph = clip(r(x - radius, y - radius, 2. * radius, 2. * radius), 0.);
            let transform = NSAffineTransform::transform();
            transform.translateXBy_yBy(x, y);
            transform.scaleBy(radius / 31.);
            transform.translateXBy_yBy(-x, -y);
            transform.concat();
            if sony {
                match key {
                    East => rim(x, y, 16., ink, 6.),
                    West => stroke(r(x - 17., y - 17., 34, 34), ink, 0., 6.),
                    North => wire(
                        &[
                            (x, y - 20.),
                            (x + 20., y + 15.),
                            (x - 20., y + 15.),
                            (x, y - 20.),
                        ],
                        ink,
                        6.,
                    ),
                    _ => {
                        wire(&[(x - 16., y - 16.), (x + 16., y + 16.)], ink, 6.);
                        wire(&[(x + 16., y - 16.), (x - 16., y + 16.)], ink, 6.);
                    }
                }
            } else if p.device.kind() != Kind::Xbox
                && let Some(key) = p.device.printed(key)
            {
                label(key, r(x - 38., y - 32., 76, 74), bright(51).center(), ink);
            }
        }
        for (bit, dx, dy) in [
            (B::UP, 0., -1.),
            (B::DOWN, 0., 1.),
            (B::LEFT, -1., 0.),
            (B::RIGHT, 1., 0.),
        ] {
            let t = p.power(bit);
            if t == 0. {
                continue;
            }
            let travel = if self.asset == "joycon1_pair" {
                63.
            } else {
                49.
            };
            let (x, y) = (
                self.cross.0 + dx * (travel + 5. * t),
                self.cross.1 + dy * (travel + 5. * t),
            );
            halo(art, x, y, 34., p.light(), t);
            dot(x, y, 51., rgb(p.light()).alpha(0.68 * t));
            let at = |u: f64, v: f64| (x + dx * u - dy * v, y + dy * u + dx * v);
            wire(&[at(-6., -13.), at(8., 0.), at(-6., 13.)], INK.alpha(t), 7.);
        }
        for (i, &(x, y)) in self.middle.iter().enumerate() {
            let bit = [B::VIEW, B::START][i];
            let t = p.power(bit);
            if t == 0. {
                continue;
            }
            let c = rgb(p.light());
            let v = t;
            halo(art, x, y, 40., p.light(), v);
            let rad = 31. + 10. * t;
            dot(x, y, rad * 2., INK.alpha(v));
            rim(x, y, rad, c.alpha(v), 6.);
            if t > 0. {
                dot(x, y, rad * 1.8, c.alpha(t));
            }
            let glyph = match (i, p.device.kind()) {
                (1, Kind::Xbox) => "line.3.horizontal",
                (1, Kind::DualSense) => "line.3.horizontal",
                (1, _) => "plus",
                (0, Kind::Xbox) => "square.on.square",
                (0, Kind::DualSense) => "rays",
                _ => "minus",
            };
            symbol(
                glyph,
                r(x - 24., y - 24., 48, 48),
                if t > 0.5 { INK.alpha(v) } else { TEXT.alpha(v) },
            );
        }
    }
    // Coordinates follow the photographed left shoulder from the grip to the
    // center. Mirror across the shell for the right trigger. The shell itself
    // hides the lower edge, so the curved lip always meets the original bevel.
    pub(super) fn stick_pin(&self, i: usize) -> Point {
        let (x, y) = self.sticks[i];
        (
            x + if i == 0 {
                -self.radius * 1.3
            } else {
                self.radius * 1.3
            },
            y,
        )
    }
    pub fn trigger_pin(&self, right: bool, value: u8) -> Point {
        let (x, y) = match self.asset {
            "ps-cut" => (166., 7.),
            "joycon1_pair" => (125., 7.),
            _ => (205., 13.),
        };
        (
            if right { self.size.0 - x } else { x },
            y - 17. * (1. - 0.60 * f64::from(value) / 255.),
        )
    }
    pub(super) fn triggers(&self, p: &Echo, size: f64) {
        let pad = p.device.pad;
        let (outer, inner, mat) = match p.device.kind() {
            Kind::DualSense | Kind::DualShock4 | Kind::DualShock3 => {
                ((113., 39.), (224., 3.), 0x1b1d22)
            }
            Kind::SwitchPro | Kind::Switch2Pro => ((126., 52.), (278., 1.), 0x25282b),
            Kind::JoyCons | Kind::JoyCons2 => ((36., 63.), (197., 1.), 0x303437),
            _ => ((136., 60.), (278., 1.), 0x26272a),
        };
        let w = inner.0 - outer.0;
        for (i, value) in [pad.left_trigger, pad.right_trigger]
            .into_iter()
            .enumerate()
        {
            let pull = match p.device.kind() {
                Kind::SwitchPro | Kind::JoyCons | Kind::JoyCons2 | Kind::Switch2Pro => {
                    f64::from(u8::from(value != 0))
                }
                _ => f64::from(value) / 255.,
            };
            let h = 38. * (1. - 0.60 * pull);
            let pt = |x: f64, y: f64| NSPoint::new(if i == 0 { x } else { self.size.0 - x }, y);
            let cap = NSBezierPath::bezierPath();
            cap.moveToPoint(pt(outer.0, outer.1));
            cap.curveToPoint_controlPoint1_controlPoint2(
                pt(inner.0 - 8., inner.1 - h),
                pt(outer.0 + w * 0.14, outer.1 - 34. - 0.5 * h),
                pt(outer.0 + w * 0.52, inner.1 - h - 2.),
            );
            cap.curveToPoint_controlPoint1_controlPoint2(
                pt(inner.0 + 16., 24.),
                pt(inner.0 + 5., inner.1 - h),
                pt(inner.0 + 11., 3.),
            );
            cap.lineToPoint(pt(inner.0 + 16., 80.));
            cap.lineToPoint(pt(outer.0, 80.));
            cap.closePath();
            let x = if i == 0 {
                outer.0
            } else {
                self.size.0 - inner.0 - 16.
            };
            let _save = clip(r(x - 100., -120., w + 228., 241), 0.);
            let color = rgb(p.light());
            if pull > 0. {
                let _light = clip(r(x - 65., -110., w + 165., 230.), 0.);
                shadow(color.alpha(0.72 * pull), 20. / size, 0.);
                rgb(mat).native().setFill();
                cap.fill();
            }
            rgb(mat).native().setFill();
            cap.fill();
            cap.addClip();
            gradient(
                r(x, inner.1 - h, w + 16., h + 32.),
                TEXT.alpha(0.075),
                INK.alpha(0.30),
            );
            if pull > 0. {
                let len = (w + 16.) * pull;
                let start = if i == 0 { x } else { x + w + 16. - len };
                gradient(r(start, -h, len, 80. + h), color, color.alpha(0.8));
            }
            rgb(0x787c84).alpha(0.9).native().setStroke();
            cap.setLineWidth(1.66 / size);
            cap.stroke();
        }
    }
    pub(super) fn bumpers(&self, p: &Echo) {
        for (i, &x) in self.shoulders.iter().enumerate() {
            let t = p.power([B::LB, B::RB][i]);
            if t == 0. {
                continue;
            }
            let dir = if i == 0 { 1. } else { -1. };
            let y = 9. + t * 6.;
            let path = NSBezierPath::bezierPath();
            path.moveToPoint(NSPoint::new(x - 62. * dir, y + 22.));
            path.curveToPoint_controlPoint1_controlPoint2(
                NSPoint::new(x + 62. * dir, y),
                NSPoint::new(x - 49. * dir, y + 10.),
                NSPoint::new(x + 31. * dir, y - 2.),
            );
            let _save = clip(r(x - 102., y - 55., 204, 130), 0.);
            let c = rgb(p.light());
            shadow(c.alpha(t), 24., 0.);
            c.alpha(t).native().setStroke();
            path.setLineWidth(18.);
            path.stroke();
            TEXT.alpha(t * 0.7).native().setStroke();
            path.setLineWidth(3.);
            path.stroke();
        }
    }
    pub fn paint(&self, art: &Artwork, p: &Echo, area: Rect) {
        let b = self.bounds(area);
        let _save = clip(area.inset(-56.), 0.);
        let transform = NSAffineTransform::transform();
        transform.translateXBy_yBy(b.x, b.y);
        transform.scaleBy(b.width / self.size.0);
        transform.concat();
        let size = b.width / self.size.0;
        // The padded alpha image casts both the contact and the wider soft shadow
        // outside the photograph. Leave more than 120 output pixels per side.
        art.paint_image(
            &format!("shade-{}", self.asset),
            r(-288, -288, self.size.0 + 576., self.size.1 + 576.),
            true,
            1.,
            0.5,
        );
        self.triggers(p, size);
        let key = if p.device.kind() == Kind::DualSense && p.joined && p.slot == 1 {
            "dualsense-red"
        } else {
            self.asset
        };
        art.paint_image(key, r(0, 0, self.size.0, self.size.1), true, 1., 0.5);
        self.bumpers(p);
        let [x, y, u, v, _, _] = super::super::panels::stick_axes(&p.device.pad).map(f64::from);
        self.stick(
            art,
            self.sticks[0],
            (x, y),
            p.power(B::LEFT_CLICK),
            p.light(),
        );
        self.stick(
            art,
            self.sticks[1],
            (u, v),
            p.power(B::RIGHT_CLICK),
            p.light(),
        );
        self.pressing(art, p, size);
    }
}
