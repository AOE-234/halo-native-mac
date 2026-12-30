//! Per-controller animation state. The Room owns the seats and decides what a press does.
use super::{Rect, draw::r, native::*};
use crate::{Device, Party};
use objc2_app_kit::NSAffineTransformNSAppKitAdditions;
use objc2_app_kit::{NSBezierPath, NSGraphicsContext, NSShadow};
use objc2_core_graphics::CGContext;
use objc2_foundation::NSAffineTransform;
use objc2_foundation::{NSPoint, NSRect, NSSize};
const LIGHT: [u32; 4] = [0x8cb8ff, 0xff9a96, 0x86f0ab, 0xffdd82];
const FILL: [(u32, u32); 4] = [
    (0x1d4fa8, 0x0f2a5c),
    (0xa8322f, 0x5a1a1c),
    (0x1e8a48, 0x0d4526),
    (0xb5821a, 0x5e420c),
];
fn brighten(code: u32, gain: f64) -> Color {
    let channel = |s: u32| (((code >> s & 255) as f64 * gain).min(255.) as u32) << s;
    rgb(channel(16) | channel(8) | channel(0))
}
fn shadow(color: Color, blur: f64, y: f64) {
    let s = NSShadow::new();
    s.setShadowColor(Some(&color.native()));
    s.setShadowBlurRadius(blur);
    s.setShadowOffset(NSSize::new(0., -y));
    s.set();
}
/// Fade disjoint pieces in place. A transparency group without a clip would
/// allocate and blend an entire 4K surface for each small footer button.
pub(super) fn fade(amount: f64, paint: impl FnOnce()) {
    if amount <= 0. {
        return;
    }
    if amount >= 1. {
        return paint();
    }
    let Some(context) = NSGraphicsContext::currentContext() else {
        return;
    };
    let _save = Saved::new();
    CGContext::set_alpha(Some(&context.CGContext()), amount);
    paint();
}
pub(super) fn alpha(amount: f64, paint: impl FnOnce()) {
    if amount <= 0. {
        return;
    }
    if amount >= 1. {
        return paint();
    }
    let Some(context) = NSGraphicsContext::currentContext() else {
        return;
    };
    let cg = context.CGContext();
    CGContext::save_g_state(Some(&cg));
    CGContext::set_alpha(Some(&cg), amount);
    // SAFETY: no auxiliary data is supplied.
    unsafe { CGContext::begin_transparency_layer(Some(&cg), None) };
    paint();
    CGContext::end_transparency_layer(Some(&cg));
    CGContext::restore_g_state(Some(&cg));
}
fn oval(x: f64, y: f64, radius: f64) {
    NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
        NSPoint::new(x - radius, y - radius),
        NSSize::new(2. * radius, 2. * radius),
    ))
    .addClip();
}
fn zoom(area: Rect, scale: f64) -> Rect {
    area.inset_by(
        area.width * (1. - scale) * 0.5,
        area.height * (1. - scale) * 0.5,
    )
}
fn ease(t: f64) -> f64 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
fn tween(a: Rect, b: Rect, t: f64) -> Rect {
    r(
        mix(a.x, b.x, t),
        mix(a.y, b.y, t),
        mix(a.width, b.width, t),
        mix(a.height, b.height, t),
    )
}
use hn_input::Kind;
pub(super) mod layers;
mod pad;
use pad::rig;
use pad::wire;

#[cfg(feature = "lobby-pictures")]
mod demo;
use crate::{Charge, Control as B, MatchPlan};
#[cfg(feature = "lobby-pictures")]
pub use demo::{Stage, prepare};
mod settings;

#[derive(Clone, Debug, Default)]
struct Echo {
    device: Device,
    joined: bool,
    slot: usize,
    offline: bool,
    age: usize,
    joined_age: usize,
    down: [u16; 16],
    pulse: usize,
    first: u16,
    release: [u16; 16],
}
impl Echo {
    fn step(&mut self, d: &Device, joined: bool, dt: usize, seat: usize) {
        let v = d.pad;
        let old = self.device.pad;
        let axes = |p: &hn_abi::services::PadState| super::panels::stick_axes(p).map(f64::from);
        let changes = axes(&v)
            .into_iter()
            .zip(axes(&old))
            .any(|(n, o)| (n - o).abs() > 0.04 && n.abs() > 0.12);
        self.pulse = if changes || v.buttons & !old.buttons != 0 {
            15
        } else {
            self.pulse.saturating_sub(dt)
        };
        if joined && !self.joined {
            self.first = (v.buttons & !old.buttons & B::JOIN)
                | if v.left_trigger >= 64 && old.left_trigger < 64 {
                    B::LB
                } else if v.right_trigger >= 64 && old.right_trigger < 64 {
                    B::RB
                } else {
                    0
                };
        }
        self.device.clone_from(d);
        self.slot = seat;
        self.age += dt;
        self.joined_age = if !joined {
            0
        } else if self.joined {
            self.joined_age + dt
        } else {
            1
        };
        self.joined = joined;
        let frames = dt.min(u16::MAX as usize) as u16;
        for i in 0..16 {
            if d.pad.buttons & (1 << i) != 0 {
                self.down[i] = if self.down[i] == 0 {
                    1
                } else {
                    self.down[i].saturating_add(frames)
                };
                self.release[i] = 8;
            } else {
                self.down[i] = 0;
                self.release[i] = self.release[i].saturating_sub(frames);
            }
        }
    }
    fn light(&self) -> u32 {
        if self.joined {
            LIGHT[self.slot]
        } else {
            0xffffff
        }
    }
    fn glow(&self) -> f64 {
        let a = super::panels::stick_axes(&self.device.pad);
        let held = self.device.pad.buttons != 0 || a.iter().any(|v| v.abs() > 0.12);
        (self.pulse as f64 / 15.)
            .powi(2)
            .max(if held { 0.92 } else { 0. })
    }
    fn held_frames(&self, bit: u16) -> u16 {
        self.down[bit.trailing_zeros() as usize]
    }
    fn power(&self, bit: u16) -> f64 {
        let i = bit.trailing_zeros() as usize;
        (f64::from(self.release[i]) / 8.).powi(2)
    }
    fn strike(&self, bit: u16) -> f64 {
        let n = self.down[bit.trailing_zeros() as usize];
        if n == 0 {
            0.
        } else {
            (1. - f64::from(n - 1) / 11.).max(0.).powi(2) * (0.42 * f64::from(n - 1)).cos()
        }
    }
    fn name(&self) -> &'static str {
        match self.device.kind() {
            Kind::Switch2Pro => "Switch 2",
            Kind::JoyCons2 => "Joy-Con 2",
            Kind::JoyConLeft | Kind::JoyConRight | Kind::JoyCon2Left | Kind::JoyCon2Right => {
                "Joy-Con"
            }
            Kind::DualSense => "PS5",
            Kind::DualShock4 => "PS4",
            Kind::Generic => "Controller",
            Kind::KeyboardMouse => "Keyboard",
            k => k
                .name()
                .trim_end_matches(" Controller")
                .trim_end_matches(" controller"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Cards {
    devices: [Echo; 4],
    pending: [Option<crate::connect::Pending>; 4],
    pub(super) count: usize,
    pub(crate) names: crate::Names,
    seats: usize,
    frame: usize,
    clock: Option<usize>,
    pub(crate) dirty: bool,
}

impl Cards {
    /// Time comes from Desk, not how many times a view happened to repaint.
    pub(crate) fn pending(&self, index: usize) -> Option<crate::connect::Pending> {
        self.pending.get(index).copied().flatten()
    }
    pub(crate) fn observe(&mut self, party: &Party, now: f64, callers: &[crate::connect::Pending]) {
        let tick = (now * 60.).round() as usize;
        let dt = self
            .clock
            .replace(tick)
            .map_or(1, |prev| tick.saturating_sub(prev));
        let previous = self.count;
        let old = std::mem::take(&mut self.pending);
        self.seats = party.seats.len();
        let seated = party.seats.iter().map(|s| (&s.device, s.online, true));
        let waiting = party
            .latest
            .iter()
            .filter(|d| !party.seats.iter().any(|s| s.device.place == d.place))
            .map(|d| (d, true, false));
        self.count = 0;
        for (i, (d, online, joined)) in seated.chain(waiting).take(4).enumerate() {
            self.count += 1;
            let e = &mut self.devices[i];
            let new = old[i].is_some()
                || i >= previous
                || e.device.kind() != d.kind()
                || e.device.twin != d.twin
                || e.device.ids != d.ids
                || e.offline == online;
            if new {
                *e = Echo::default();
            }
            let changed = new
                || e.joined != joined
                || online
                    && (!d.looks_like(&e.device, true) || e.device.pad.buttons != d.pad.buttons);
            let busy = e.age < 21
                || (e.joined && e.joined_age < 65)
                || e.pulse > 0
                || (0..16)
                    .any(|b| e.down[b] > 0 && e.down[b] < 48 || e.down[b] == 0 && e.release[b] > 0);
            if changed || (busy && dt > 0) {
                self.dirty = true;
                e.step(d, joined, if new { 1 } else { dt }, i);
                e.offline = !online;
                if !online {
                    e.device.pad = Default::default();
                }
            }
        }
        // Radio sightings are presentation only. No fake devices go into Party or launch.
        for &caller in callers.iter().take(4 - self.count) {
            let i = self.count;
            self.count += 1;
            self.pending[i] = Some(caller);
            let e = &mut self.devices[i];
            if old[i].map(|p| p.spot) != Some(caller.spot) {
                *e = Echo::default();
                e.device.kind = Some(caller.kind);
                e.slot = i;
            }
            if e.age < 21 && dt > 0 {
                self.dirty = true;
                e.age += dt;
            }
        }
        if previous != self.count || old != self.pending {
            self.dirty = true;
        }
        self.devices[self.count..previous.max(self.count)].fill_with(Echo::default);
        let hint = |f: usize| if f < 480 { 0 } else { 1 + (f - 480) / 180 };
        let frame = if self.count == 0 {
            self.frame.saturating_add(dt)
        } else {
            0
        };
        self.dirty |= hint(frame) != hint(self.frame);
        self.frame = frame;
    }
    // A stationary picture behind a modal or a transition. Never capture a
    // pressed button or a partial entrance as a permanent controller state.
    pub(super) fn at_rest(&mut self) {
        for e in &mut self.devices {
            e.device.pad = Default::default();
            e.down = [0; 16];
            e.release = [0; 16];
            e.age = 65;
            e.joined_age = 65;
            e.pulse = 0;
        }
    }
    pub(super) fn same_players(&self, other: &Self) -> bool {
        self.count == other.count
            && self.seats == other.seats
            && self.pending == other.pending
            && self.devices[..self.count]
                .iter()
                .zip(&other.devices)
                .all(|(a, b)| {
                    a.joined == b.joined
                        && a.offline == b.offline
                        && a.device.kind() == b.device.kind()
                        && a.device.battery == b.device.battery
                })
    }
    pub(super) fn seats_present(&self) -> bool {
        self.seats > 0
    }
    fn joined(&self) -> usize {
        self.seats
    }
    pub(super) fn bumper_active(&self) -> bool {
        self.devices
            .iter()
            .any(|e| e.power(B::LB) > 0. || e.power(B::RB) > 0.)
    }
    pub(super) fn bumper(&self, bit: u16) -> (Color, f64) {
        let owner = self
            .devices
            .iter()
            .take(self.seats)
            .max_by(|a, b| a.power(bit).total_cmp(&b.power(bit)));
        owner.map_or((BLUE, 0.), |e| (rgb(e.light()), e.power(bit)))
    }
    pub(super) fn footer_progress(&self) -> f64 {
        ease(self.devices[0].joined_age as f64 / 14.4)
    }

    fn pad_area(&self, i: usize, small: f64) -> Rect {
        let x = 688. + 408. * (i % 2) as f64;
        let y = 298. + 244. * (i / 2) as f64;
        tween(
            r(x + 24., y + 86., 344, 236),
            r(x + 157., y + 46., 218, 151),
            small,
        )
    }
    pub(super) fn players(&self, art: &Artwork, moving: Option<usize>, focus: Option<usize>) {
        let count = self.count;
        if count == 0 {
            if self.frame >= 480 {
                let index = ((self.frame - 480) / 180) % 4;
                let (photo, title, width, h, points): (&str, &str, f64, f64, &[(f64, f64)]) =
                    match index {
                        0 => ("xbox_top", "Xbox", 504., 151., &[(0.422, 0.697)]),
                        1 => (
                            "playstation",
                            "PlayStation",
                            388.,
                            256.,
                            &[(0.263, 0.121), (0.5, 0.48)],
                        ),
                        2 => ("switch_pro_top", "Switch Pro", 504., 147., &[(0.393, 0.45)]),
                        _ => ("joycon1_rail_sync", "Joy-Con", 520., 73., &[(0.6, 0.495)]),
                    };
                let b = r(1088. - width / 2., 498. - h / 2., width, h);
                art.paint_image(photo, b, true, 1., 0.5);
                for &(u, v) in points {
                    let (x, y) = (b.x + u * width, b.y + v * h);
                    circle(r(x - 18., y - 18., 36, 36), INK, 7.);
                    circle(r(x - 18., y - 18., 36, 36), TEXT, 3.);
                }
                label(
                    format!(
                        "{title} · {}",
                        match index {
                            0 => "Turn on, then hold top button",
                            1 => "Hold both until light flashes",
                            _ => "Hold until lights flash",
                        }
                    ),
                    r(688, 648, 800, 60),
                    heading(36).min(26).center(),
                    TEXT,
                );
                return;
            }
            let guide = rig(Kind::Xbox);
            let area = r(894, 352, 388, 268);
            art.paint_image(guide.asset, guide.bounds(area), true, 0.92, 0.5);
            label(
                "Turn on a controller",
                r(688, 634, 800, 66),
                heading(44).center(),
                TEXT,
            );
            return;
        }
        let t = if count > 2 {
            (self.devices[2].age as f64 / 19.2).min(1.)
        } else {
            0.
        };
        let travel = if t >= 1. {
            1.
        } else {
            1. - (1. + 8. * t) * (-8. * t).exp()
        };
        for (i, e) in self.devices.iter().take(count).enumerate() {
            if art.layered && moving.is_none() && self.pending[i].is_none() {
                continue;
            }
            let x = 688. + 408. * (i % 2) as f64;
            let y = 298. + 244. * (i / 2) as f64;
            let small = if i < 2 { travel } else { 1. };
            let base = r(x, y, 392, mix(470., 226., small));
            let fade = if i >= 2 {
                ease((e.age as f64 - 7.) / 12.)
            } else {
                ease(e.age as f64 / 9.6)
            };
            let area = self.pad_area(i, small);
            let area = zoom(area, 0.85 + 0.15 * fade);
            alpha(fade, || {
                self.tile(
                    art,
                    i,
                    base,
                    area,
                    small,
                    (moving != Some(i), focus == Some(i)),
                )
            });
        }
        if count == 1 || count == 3 {
            let cy = if count == 1 { 533. } else { 655. };
            symbol(
                "plus.circle",
                r(1261, cy - 31., 62, 62),
                MUTED.alpha(0.58 * ease(if count == 1 { 1. } else { (t - 0.42) * 1.8 })),
            );
        }
    }
    fn tile(
        &self,
        art: &Artwork,
        i: usize,
        base: Rect,
        area: Rect,
        small: f64,
        (show_pad, focus): (bool, bool),
    ) {
        let e = &self.devices[i];
        let c = rgb(e.light());
        let light = e.glow();
        let age = e.joined_age as f64;
        let card = if show_pad {
            zoom(base, 1. + 0.015 * light)
        } else {
            base
        };
        let photo = rig(e.device.kind());
        let source = photo.join_point(area, e.first);
        let (a, b) = FILL[i];
        let wipe = ease(age / 10.8);
        if light > 0. && e.joined {
            let _clip = clip(card.inset(-50.), 0.);
            shadow(rgb(a).alpha(0.65 * light), 40., 0.);
            fill(card, rgb(a).alpha(0.65 * light), 14.);
        }
        {
            let _mask = clip(card, 14.);
            gradient(card, rgb(0x2c4158).alpha(0.84), INK.alpha(0.7));
            if e.joined {
                if wipe < 1. {
                    oval(
                        source.0,
                        source.1,
                        card.width.hypot(card.height) * wipe * 0.76,
                    );
                }
                gradient(
                    card,
                    brighten(a, 0.85 + 0.50 * light),
                    brighten(b, 0.85 + 0.50 * light),
                );
                if light > 0. {
                    let _save = clip(card, 14.);
                    shadow(c.alpha(0.62 * light), 30., 0.);
                    stroke(card, c.alpha(light), 14., 4.);
                }
            }
        }
        if focus {
            stroke(card, INK, 14., 5.83);
            stroke(card, GOLD, 14., 3.33);
        } else {
            stroke(card, c.alpha(0.20 + 0.80 * light), 14., 1. + 2.33 * light);
        }
        if let Some(pending) = self.pending[i] {
            let failed = pending.step == crate::XboxStep::Failed;
            let ink = if failed { ALERT } else { BLUE };
            if pending.step == crate::XboxStep::Asking {
                let top = mix(card.y + 326., card.y + 18., small);
                mac_click(r(card.x + 24., top, 64, 54));
                label(
                    pending.label(),
                    r(card.x + 96., top, 278, 54),
                    bright(27).min(22),
                    TEXT,
                );
                let preview = if small > 0.5 {
                    r(card.mid_x() - 94., top + 62., 188, 128)
                } else {
                    area
                };
                art.paint_image(photo.asset, photo.bounds(preview), true, 0.62, 0.5);
                return;
            }
            let text = pending.label();
            let mid = mix(card.max_y() - 110., card.y + 88., small);
            let left = card.x + mix(24., 12., small);
            let width = mix(344., 146., small);
            let style = bright(28).min(22).center();
            let icon = if failed {
                "arrow.clockwise"
            } else {
                "antenna.radiowaves.left.and.right"
            };
            symbol(icon, r(left + width * 0.5 - 17., mid - 49., 34, 34), ink);
            label(text, r(left, mid - 12., width, 68), style.multi(), ink);
            label(
                if failed { "Try again" } else { e.name() },
                r(left, mid + 55., width, 44),
                bright(25).min(22).center(),
                SECONDARY,
            );
            art.paint_image(
                photo.asset,
                photo.bounds(area),
                true,
                if failed { 0.32 } else { 0.55 },
                0.5,
            );
            return;
        }
        let spring = if !e.joined {
            0.
        } else if age < 9.6 {
            ease(age / 9.6)
        } else {
            let u = (age - 9.6) / 60. * std::f64::consts::TAU / 0.42;
            (-0.58 * u).exp() * ((0.815 * u).cos() + 0.712 * (0.815 * u).sin())
        };
        let area = zoom(area, 1. + 0.10 * spring + 0.015 * light);
        if e.offline {
            symbol(
                "gamecontroller.slash",
                area.inset_by(area.width * 0.28, area.height * 0.28),
                ALERT,
            );
        } else if show_pad {
            photo.paint(art, e, area);
        }
        if e.joined && age < 33. {
            let t = age / 33.;
            let rad = 9. + 36.7 * ease(t);
            circle(
                r(source.0 - rad, source.1 - rad, 2. * rad, 2. * rad),
                TEXT.alpha((1. - t).powi(2)),
                3.,
            );
        }
        let x = base.x;
        let y = base.y;
        // Leave the controller's path clear as the card gets shorter.
        let rise = ((small - 0.56) / 0.44).clamp(0., 1.);
        let mid = y + 393. - 204. * small - 108. * rise * rise * (3. - 2. * rise);
        if e.joined {
            let land = ((age - 3.6) / 12.).clamp(0., 1.);
            let scale = 1.5 - 0.5 * ease(land);
            alpha((land * 3.).min(1.), || {
                let number = r(x + mix(24., 12., small), mid - 39., 91, 78);
                label(
                    format!("P{}", i + 1),
                    zoom(number, scale),
                    heading((67. * scale) as u16).center(),
                    TEXT,
                );
                let tv = tween(
                    r(x + 300., mid - 18., 61, 36),
                    r(x + 106., mid - 14., 44, 28),
                    ease((small - 0.35) / 0.55),
                );
                let visible = (1. - small * 2.9).max(0.).max((small - 0.94) / 0.06);
                stroke(tv, TEXT.alpha(visible), 0., 1.6);
                fill(
                    super::draw::split_cell(tv, self.joined(), i).inset(3.),
                    TEXT.alpha(visible),
                    0.,
                );
            });
        } else {
            let prompt = tween(
                r(x + 14., mid - 26., 196, 52),
                r(x + 6., mid - 44., 156, 88),
                small,
            );
            label(
                "Press a button",
                prompt,
                if small > 0.45 {
                    heading(27).multi().center()
                } else {
                    heading(30).min(22).center()
                },
                TEXT,
            );
        }
        let name = if e.offline {
            "Turn back on"
        } else {
            self.names[i]
                .as_deref()
                .filter(|_| e.joined)
                .unwrap_or_else(|| e.name())
        };
        let wide = if e.joined {
            r(x + 126., mid - 22., 169, 53)
        } else {
            r(x + 211., mid - 22., 156, 53)
        };
        let compact = r(x + 10., y + 116., 146, 54);
        // Fade between the two baselines while the shell moves, keeping type off the sticks.
        if small < 0.36 {
            alpha(1. - small / 0.36, || {
                plate_name(
                    name,
                    wide,
                    if e.joined {
                        bright(30).min(22)
                    } else {
                        bright(27).min(22).right()
                    },
                    TEXT,
                );
            });
        }
        if small > 0.92 {
            alpha((small - 0.92) / 0.08, || {
                plate_name(name, compact, bright(29).min(22), TEXT);
            });
        }
    }
}

fn plate_name(name: &str, rect: Rect, style: Style, ink: Color) {
    let minimum = text_width(name, bright(22)).ceil() + 2.;
    if minimum > rect.width {
        // Eight wide capitals still get the full height of the type.
        let _save = clip(rect, 0.);
        let t = NSAffineTransform::transform();
        t.translateXBy_yBy(rect.x, rect.y);
        t.scaleXBy_yBy(rect.width / minimum, 1.);
        t.concat();
        label(name, r(0, 0, minimum, rect.height), bright(22), ink);
    } else {
        label(name, rect, style, ink);
    }
}
