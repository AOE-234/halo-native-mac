//! Nintendo's Switch 1 controllers from their own reports: a Pro Controller, one Joy-Con over Bluetooth or in the charging
//! grip, and copies of other makers that speak the same protocol.
//!
//! macOS drives these itself, but shows two identical Pro Controllers on cables as one, and a lone Joy-Con as less than a
//! gamepad. So these are read here when [`arbiter`](crate::arbiter) says so. The handshake is the console's: by cable first
//! open the line, then one command after another, never faster than one in 60 ms, or the controller drops them.
use super::{
    nintendo::{HIGH_HZ, LOW_HZ, Source, Stick, bands, lights, sideways, whole},
    *,
};
use crate::glyphs::Kind;
use std::collections::VecDeque;

const REST: f32 = 0.07;
/// Between two commands, and until one counts as lost.
const PACE: Duration = Duration::from_millis(60);
const LOST: Duration = Duration::from_millis(200);
const TRIES: u8 = 3;

const INFO: u8 = 0x02;
const MODE: u8 = 0x03;
const READ: u8 = 0x10;
const LIGHTS: u8 = 0x30;
const SENSOR: u8 = 0x40;
const VIBRATION: u8 = 0x48;
/// Places in the controller's memory: the sensor's calibration, and both sticks' from the factory and from the player.
const SENSOR_AT: u32 = 0x6020;
const FACTORY_AT: u32 = 0x603d;
const PLAYER_AT: u32 = 0x8010;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// Opens the line of a controller on a cable.
    Line(u8),
    Command(u8, Vec<u8>),
}

struct Sensor {
    accel: [f32; 3],
    gyro: [f32; 3],
    still: [f32; 3],
}
impl Default for Sensor {
    fn default() -> Self {
        Self {
            accel: [1. / 4096.; 3],
            gyro: [0.061; 3],
            still: [0.; 3],
        }
    }
}

pub struct Switch1 {
    kind: Kind,
    /// In the charging grip a Joy-Con does not say which one it is until it is asked.
    unknown_side: bool,
    usb: bool,
    counter: u8,
    line: VecDeque<Ask>,
    /// When the first of the line was sent, how often, and whether it was answered.
    sent: Option<(Duration, u8, bool)>,
    began: Duration,
    patience: Duration,
    full: Option<Duration>,
    heard: bool,
    sticks: [Stick; 2],
    simple: [super::hid::Drift; 4],
    sensor: Sensor,
    address: Option<String>,
    buzz: Buzz,
}

/// HD rumble for one actuator: two bands, each a pitch and a strength on scales of their own.
fn hum(motors: Motors) -> [u8; 4] {
    let pitch = |hz: f32| (32. * (hz / 10.).log2()).round() as u32;
    let (high, low) = ((pitch(HIGH_HZ) - 0x60) * 4, pitch(LOW_HZ) - 0x40);
    let [strong_low, strong_high] = bands(motors).map(strength);
    [
        high as u8,
        (2 * strong_high + (high >> 8)) as u8,
        (low | (strong_low & 1) << 7) as u8,
        ((strong_low >> 1) + 0x40) as u8,
    ]
}
/// 0 to 1 as the controller's code, 0 to 100: the last one that is not stronger.
fn strength(wanted: f32) -> u32 {
    let of = |code: u32| {
        let c = code as f32;
        match code {
            0 => 0.,
            1..16 => (c / 4.).exp2() / 120.,
            16..32 => (c / 16.).exp2() / 17.,
            _ => (c / 32.).exp2() / 8.7,
        }
    };
    (0..=100)
        .rev()
        .find(|&code| of(code) <= wanted)
        .unwrap_or(0)
}
/// The rumble report, for both actuators.
pub fn rumble(counter: u8, motors: Motors, length: usize) -> Vec<u8> {
    let mut out = vec![0; length];
    (out[0], out[1]) = (0x10, counter & 0x0f);
    let hum = hum(motors);
    out[2..6].copy_from_slice(&hum);
    out[6..10].copy_from_slice(&hum);
    out
}

fn address(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Switch1 {
    pub fn new(product: u16, usb: bool) -> Self {
        Self {
            kind: match product {
                0x2006 => Kind::JoyConLeft,
                0x2007 => Kind::JoyConRight,
                _ => Kind::SwitchPro,
            },
            unknown_side: product == 0x200e,
            usb,
            counter: 0,
            line: VecDeque::new(),
            sent: None,
            began: Duration::ZERO,
            patience: Duration::from_secs(2),
            full: None,
            heard: false,
            sticks: Default::default(),
            simple: Default::default(),
            sensor: Sensor::default(),
            address: None,
            buzz: Buzz::default(),
        }
    }
    fn length(&self) -> usize {
        if self.usb { 64 } else { 49 }
    }
    fn count(&mut self) -> u8 {
        self.counter = self.counter.wrapping_add(1);
        self.counter & 0x0f
    }

    fn handshake(&mut self, now: Duration) {
        let read = |at: u32, len: u8| {
            let mut arg = at.to_le_bytes().to_vec();
            arg.push(len);
            Ask::Command(READ, arg)
        };
        let lights = self
            .line
            .iter()
            .rfind(|a| matches!(a, Ask::Command(LIGHTS, _)))
            .cloned();
        self.line.clear();
        if self.usb {
            // Hello, three megabits, hello again, and no time limit.
            self.line.extend([2, 3, 2, 4].map(Ask::Line));
        }
        self.line.extend([
            Ask::Command(INFO, vec![]),
            Ask::Command(MODE, vec![0x30]),
            Ask::Command(SENSOR, vec![1]),
            Ask::Command(VIBRATION, vec![1]),
            read(SENSOR_AT, 24),
            read(FACTORY_AT, 18),
            read(PLAYER_AT, 22),
        ]);
        self.line.extend(lights);
        (self.sent, self.began) = (None, now);
    }

    /// Sends the next command when the last one is done with.
    fn go_on(&mut self, now: Duration, out: &mut Out) {
        if let Some((at, tries, answered)) = self.sent {
            let since = now.saturating_sub(at);
            if since < PACE || !answered && since < LOST {
                return;
            }
            if answered || tries >= TRIES {
                self.line.pop_front();
                self.sent = None;
            }
        }
        let Some(ask) = self.line.front().cloned() else {
            return;
        };
        let mut packet = vec![0; self.length()];
        match ask {
            Ask::Line(what) => (packet[0], packet[1]) = (0x80, what),
            Ask::Command(command, arg) => {
                (packet[0], packet[1]) = (0x01, self.count());
                let silent = [0x00, 0x01, 0x40, 0x40];
                packet[2..6].copy_from_slice(&silent);
                packet[6..10].copy_from_slice(&silent);
                packet[10] = command;
                packet[11..11 + arg.len()].copy_from_slice(&arg);
            }
        }
        self.sent = Some((now, self.sent.map_or(1, |(_, n, _)| n + 1), false));
        out.send.push(Send::Report(packet));
    }

    fn answered(&mut self, r: &[u8]) {
        if r.len() < 20 || r[13] & 0x80 == 0 {
            return;
        }
        if let (Some(Ask::Command(command, _)), Some(sent)) = (self.line.front(), &mut self.sent)
            && *command == r[14]
        {
            sent.2 = true;
        }
        if r[14] == INFO && r.len() >= 25 {
            if self.unknown_side && matches!(r[17], 1 | 2) {
                self.unknown_side = false;
                self.kind = if r[17] == 1 {
                    Kind::JoyConLeft
                } else {
                    Kind::JoyConRight
                };
            }
            self.address = Some(address(&r[19..25]));
        }
        let data = &r[20..];
        if r[14] != READ || data.len() < usize::from(r[19]) {
            return;
        }
        match (u32_at(r, 15), r[19]) {
            (SENSOR_AT, 24..) => {
                for i in 0..3 {
                    let [zero, one, still, turning] =
                        [0, 6, 12, 18].map(|at| f32::from(i16_at(data, at + 2 * i)));
                    if (one - zero).abs() > 1. {
                        self.sensor.accel[i] = 4. / (one - zero);
                    }
                    if (turning - still).abs() > 1. {
                        // Controllers store this in one of two scales. The part's own is known, so the nearer is right.
                        let scale = [816., 936.].map(|k| k / (turning - still));
                        let nearer = (scale[0] - 0.061).abs() <= (scale[1] - 0.061).abs();
                        self.sensor.gyro[i] = if nearer { scale[0] } else { scale[1] };
                    }
                    self.sensor.still[i] = still;
                }
            }
            (FACTORY_AT, 18..) => {
                self.calibrate(0, &data[..9], Source::Factory);
                self.calibrate(1, &data[9..18], Source::Factory);
            }
            (PLAYER_AT, 22..) => {
                for side in 0..2 {
                    let block = &data[11 * side..11 * side + 11];
                    if block[..2] == [0xb2, 0xa1] {
                        self.calibrate(side, &block[2..], Source::Player);
                    }
                }
            }
            _ => {}
        }
    }
    fn calibrate(&mut self, side: usize, data: &[u8], source: Source) {
        let [a, b, c] = [0, 3, 6].map(|at| pair12(&data[at..]));
        let (middle, below, above) = if side == 0 { (b, c, a) } else { (a, b, c) };
        self.sticks[side].calibrate(middle, below, above, source);
    }

    fn motion(&self, r: &[u8]) -> Option<Motion> {
        // Three samples, the newest last. All zeros: the sensor is off.
        let v: [i16; 6] = std::array::from_fn(|i| i16_at(r, 37 + 2 * i));
        if v == [0; 6] {
            return None;
        }
        let a: [f32; 3] = std::array::from_fn(|i| f32::from(v[i]) * self.sensor.accel[i]);
        let g: [f32; 3] = std::array::from_fn(|i| {
            ((f32::from(v[3 + i]) - self.sensor.still[i]) * self.sensor.gyro[i]).to_radians()
        });
        // Along the controller is x and out of its face z; a right Joy-Con has the part upside down.
        Some(if self.kind == Kind::JoyConRight {
            Motion {
                gravity: [-a[1], -a[0], a[2]],
                turning: [g[1], g[0], -g[2]],
            }
        } else {
            Motion {
                gravity: [a[1], -a[0], -a[2]],
                turning: [-g[1], g[0], g[2]],
            }
        })
    }

    fn input(&mut self, r: &[u8], out: &mut Out) {
        self.heard = true;
        let bits = u32::from(r[3]) | u32::from(r[4]) << 8 | u32::from(r[5]) << 16;
        let raw = [pair12(&r[6..]), pair12(&r[9..])];
        let motion = (r[0] == 0x30 && r.len() >= 49)
            .then(|| self.motion(r))
            .flatten();
        out.battery = Some(Battery {
            level: f32::from(r[2] >> 5).min(4.) / 4.,
            charging: r[2] & 0x10 != 0,
        });
        if self.kind.is_sideways() {
            let right = self.kind == Kind::JoyConRight;
            let half = if right {
                nintendo::RIGHT_HALF
            } else {
                nintendo::LEFT_HALF
            };
            out.half = Some(Half {
                right,
                buttons: bits & half,
                stick: self.sticks[usize::from(right)].read(raw[usize::from(right)]),
                rest: REST,
                motion,
            });
        } else {
            let [left, right] = [0, 1].map(|s| self.sticks[s].read(raw[s]));
            out.pad = Some(whole(bits, left, right));
            out.motion = motion;
        }
    }

    /// What a controller sends that was never asked for more: buttons, a hat and raw sticks.
    fn simple(&mut self, r: &[u8]) -> RawPad {
        use nintendo::*;
        const ORDER: [u32; 13] = [
            B,
            A,
            Y,
            X,
            L,
            R,
            ZL,
            ZR,
            MINUS,
            PLUS,
            LEFT_STICK,
            RIGHT_STICK,
            HOME,
        ];
        let pressed = u16_at(r, 1);
        let bits = (0..13)
            .filter(|i| pressed >> i & 1 != 0)
            .fold(0, |all, i| all | ORDER[i]);
        let axes: [f32; 4] = std::array::from_fn(|i| {
            self.simple[i].read(f32::from(u16_at(r, 4 + 2 * i)) / 32767.5 - 1.)
        });
        let mut pad = whole(bits, [axes[0], -axes[1]], [axes[2], -axes[3]]);
        pad.buttons |= super::hid::hat(i32::from(r[3]));
        pad
    }
}

impl Driver for Switch1 {
    fn start(&mut self, now: Duration, out: &mut Out) {
        self.handshake(now);
        self.go_on(now, out);
    }
    fn report(&mut self, now: Duration, r: &[u8], out: &mut Out) {
        match r.first() {
            Some(0x30) if r.len() >= 12 => {
                self.full = Some(now);
                self.patience = Duration::from_secs(2);
                if !self.unknown_side {
                    self.input(r, out);
                }
            }
            Some(0x21) => {
                self.answered(r);
                // The buttons come along, but not from every copy, and not before the first real report.
                if self.full.is_some()
                    && !self.unknown_side
                    && r.len() >= 12
                    && r[6..12].iter().all(|&b| b != 0)
                {
                    self.input(r, out);
                }
            }
            Some(0x3f) if r.len() >= 12 && self.kind == Kind::SwitchPro && !self.unknown_side => {
                if self
                    .full
                    .is_none_or(|at| now.saturating_sub(at) > Duration::from_millis(500))
                {
                    self.heard = true;
                    out.pad = Some(self.simple(r));
                }
            }
            Some(0x81) if r.len() >= 2 => {
                if let (Some(Ask::Line(what)), Some(sent)) = (self.line.front(), &mut self.sent) {
                    sent.2 |= *what == r[1];
                }
            }
            _ => {}
        }
        self.go_on(now, out);
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        // Waking up, the Mac can put a controller back into its simple mode.
        let quiet = now.saturating_sub(self.full.unwrap_or_default().max(self.began));
        if self.line.is_empty() && quiet > self.patience {
            self.patience = (self.patience * 2).min(Duration::from_secs(8));
            self.handshake(now);
        }
        self.go_on(now, out);
        if self.line.is_empty()
            && let Some(motors) = self.buzz.due(now, Duration::from_millis(40))
        {
            let count = self.count();
            out.send
                .push(Send::Newest(rumble(count, motors, self.length())));
        }
    }
    fn busy(&self) -> bool {
        !self.line.is_empty() || self.buzz.busy()
    }
    fn seat(&mut self, player: Option<usize>, _: &mut Out) {
        self.buzz.quiet();
        let ask = Ask::Command(LIGHTS, vec![lights(player)]);
        // One that is on its way already stays, or its answer would count for this one.
        let sent = usize::from(self.sent.is_some());
        let mut at = 0;
        self.line.retain(|a| {
            at += 1;
            at <= sent || !matches!(a, Ask::Command(LIGHTS, _))
        });
        self.line.push_back(ask);
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        let count = self.count();
        out.send.push(Send::Report(rumble(
            count,
            Motors::default(),
            self.length(),
        )));
    }
    fn kind(&self) -> Kind {
        self.kind
    }
    fn rest(&self) -> [f32; 2] {
        [REST; 2]
    }
    fn id(&self) -> Option<String> {
        self.address.clone()
    }
    fn heard(&self) -> bool {
        self.heard
    }
}

/// A lone Joy-Con of either Switch, as the pad it is.
pub fn alone(half: &Half) -> RawPad {
    sideways(half.buttons, half.right, half.stick)
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};
    use crate::button;

    fn pack(v: [u16; 2]) -> [u8; 3] {
        [v[0] as u8, (v[0] >> 8 | v[1] << 4) as u8, (v[1] >> 4) as u8]
    }
    fn report(bits: u32, left: [u16; 2], right: [u16; 2]) -> Vec<u8> {
        let mut r = vec![0; 49];
        (r[0], r[2]) = (0x30, 0x91);
        r[3..6].copy_from_slice(&bits.to_le_bytes()[..3]);
        r[6..9].copy_from_slice(&pack(left));
        r[9..12].copy_from_slice(&pack(right));
        r
    }
    fn answer(command: u8, data: &[u8]) -> Vec<u8> {
        let mut r = vec![0; 49];
        (r[0], r[13], r[14]) = (0x21, 0x90, command);
        r[15..15 + data.len()].copy_from_slice(data);
        r
    }
    fn memory(at: u32, data: &[u8]) -> Vec<u8> {
        let mut all = at.to_le_bytes().to_vec();
        all.push(data.len() as u8);
        all.extend(data);
        answer(READ, &all)
    }
    const MIDDLE: [u16; 2] = [2048, 2048];

    /// Plays the controller's part until it has nothing more to ask. Returns the commands it was sent.
    fn talk(
        pad: &mut Switch1,
        reply: impl Fn(u8, &[u8]) -> Option<Vec<u8>>,
    ) -> (Vec<u8>, Duration) {
        let mut out = Out::default();
        let mut now = ms(0);
        pad.start(now, &mut out);
        let mut asked = vec![];
        while pad.busy() {
            assert!(now < ms(20_000));
            for send in std::mem::take(&mut out.send) {
                let Send::Report(p) = send else {
                    panic!("{send:?}")
                };
                assert_eq!(p.len(), pad.length());
                let line = p[0] == 0x80;
                asked.push(if line { p[1] } else { p[10] });
                let r = if line {
                    (p[1] != 4).then(|| vec![0x81, p[1]])
                } else {
                    reply(p[10], &p[11..])
                };
                if let Some(r) = r {
                    pad.report(now, &r, &mut out);
                }
            }
            now += ms(15);
            pad.tick(now, &mut out);
        }
        (asked, now)
    }
    fn genuine(side: u8) -> impl Fn(u8, &[u8]) -> Option<Vec<u8>> {
        move |command, arg| {
            Some(match (command, arg) {
                (INFO, _) => answer(INFO, &[3, 0x48, side, 2, 0x98, 0xb6, 0xe9, 1, 2, 3]),
                (READ, [0x3d, 0x60, ..]) => {
                    let mut d = vec![];
                    for v in [
                        [1500; 2],
                        [2000, 2100],
                        [1000; 2],
                        [2050; 2],
                        [1100; 2],
                        [1300; 2],
                    ] {
                        d.extend(pack(v));
                    }
                    memory(FACTORY_AT, &d)
                }
                (READ, [0x10, 0x80, ..]) => memory(PLAYER_AT, &[0xff; 22]),
                (READ, _) => memory(SENSOR_AT, &[0; 24]),
                _ => answer(command, &[]),
            })
        }
    }

    #[test]
    fn a_pro_controller_on_a_cable_is_opened_asked_and_calibrated() {
        let mut pad = Switch1::new(0x2009, true);
        let (asked, now) = talk(&mut pad, genuine(3));
        assert_eq!(
            asked,
            [
                2, 3, 2, 4, 4, 4, INFO, MODE, SENSOR, VIBRATION, READ, READ, READ
            ]
        );
        assert_eq!(pad.id().as_deref(), Some("98b6e9010203"));
        // The left stick's calibration comes in another order than the right one's.
        let out = feed(
            &mut pad,
            now,
            &report(nintendo::B, [2000, 3600], [950, 2050]),
        );
        let got = out.pad.unwrap();
        assert_eq!(
            (got.buttons, got.left, got.right),
            (button::A, [0., 1.], [-1., 0.])
        );
        assert_eq!(
            out.battery,
            Some(Battery {
                level: 1.,
                charging: true
            })
        );
    }

    #[test]
    fn a_players_own_calibration_wins() {
        let mut pad = Switch1::new(0x2009, false);
        talk(&mut pad, |command, arg| {
            if arg.starts_with(&[0x10, 0x80]) {
                let mut d = vec![0xb2, 0xa1];
                for v in [[1000; 2], [2200; 2], [1000; 2]] {
                    d.extend(pack(v));
                }
                d.extend([0xff; 11]);
                return Some(memory(PLAYER_AT, &d));
            }
            genuine(3)(command, arg)
        });
        let got = feed(&mut pad, ms(9000), &report(0, [2700, 2200], [2050, 2050]))
            .pad
            .unwrap();
        assert_eq!((got.left, got.right), ([0.5, 0.], [0., 0.]));
    }

    #[test]
    fn joy_cons_give_their_half_and_the_grip_says_which_it_is() {
        for (product, side) in [(0x2006, 1), (0x2007, 2), (0x200e, 1), (0x200e, 2)] {
            let mut pad = Switch1::new(product, product == 0x200e);
            if product == 0x200e {
                assert!(
                    feed(&mut pad, ms(0), &report(0xff_ffff, MIDDLE, MIDDLE))
                        .half
                        .is_none()
                );
            }
            let (_, now) = talk(&mut pad, genuine(side));
            let out = feed(
                &mut pad,
                now,
                &report(0xff_ffff, [3500, 2100], [2050, 3350]),
            );
            let half = out.half.unwrap();
            assert!(out.pad.is_none());
            assert_eq!(half.right, side == 2);
            let expect = if half.right {
                nintendo::RIGHT_HALF
            } else {
                nintendo::LEFT_HALF
            };
            assert_eq!(half.buttons, expect);
            assert_eq!(half.stick, if half.right { [0., 1.] } else { [1., 0.] });
        }
    }

    #[test]
    fn an_unanswered_command_is_repeated_and_then_left() {
        let mut pad = Switch1::new(0x2009, false);
        let (asked, now) = talk(&mut pad, |_, _| None);
        assert_eq!(asked.len(), 7 * 3);
        // Then the simple report has to do. Its middle is wherever the sticks are first.
        let mut r = vec![0x3f, 0b1, 0b1_0000, 2, 0, 0x8a, 0, 0x80, 0, 0x80, 0, 0x80];
        let got = feed(&mut pad, now, &r).pad.unwrap();
        assert_eq!(got.buttons, button::A | button::RIGHT | button::GUIDE);
        assert_eq!(got.left, [0., 0.]);
        r[4..8].copy_from_slice(&[0xff, 0xff, 0, 0]);
        let got = feed(&mut pad, now, &r).pad.unwrap();
        assert!(got.left[0] > 0.9 && got.left[1] > 0.9, "{got:?}");
        // As soon as there are full reports, simple ones no longer count.
        feed(&mut pad, now, &report(0, MIDDLE, MIDDLE));
        assert!(feed(&mut pad, now, &r).pad.is_none());
    }

    #[test]
    fn it_is_asked_again_when_it_falls_silent() {
        let mut pad = Switch1::new(0x2009, false);
        let (_, now) = talk(&mut pad, genuine(3));
        feed(&mut pad, now, &report(0, MIDDLE, MIDDLE));
        assert!(ticked(&mut pad, now + ms(1900)).is_empty());
        let sent = ticked(&mut pad, now + ms(2100));
        assert!(matches!(&sent[..], [Send::Report(p)] if p[10] == INFO));
    }

    #[test]
    fn lights_and_rumble() {
        let mut pad = Switch1::new(0x2009, false);
        let (_, now) = talk(&mut pad, genuine(3));
        feed(&mut pad, now, &report(0, MIDDLE, MIDDLE));
        pad.seat(Some(2), &mut Out::default());
        pad.seat(Some(1), &mut Out::default());
        let sent = ticked(&mut pad, now);
        assert!(matches!(&sent[..], [Send::Report(p)] if p[10..12] == [LIGHTS, 3]));
        feed(&mut pad, now, &answer(LIGHTS, &[]));
        pad.rumble(Motors {
            low: 65535,
            high: 0,
        });
        let sent = ticked(&mut pad, now + ms(60));
        assert!(
            matches!(&sent[..], [Send::Newest(p)] if p[0] == 0x10 && p[2..6] == p[6..10] && p.len() == 49)
        );
        // Known from the notes: silence at 160 and 320 Hz is 00 01 40 40, full strength is code 100.
        assert_eq!(hum(Motors::default()), [0, 1, 0x40, 0x40]);
        assert_eq!([0., 0.01, 0.13, 1.01].map(strength), [0, 1, 18, 100]);
        assert_eq!(
            hum(Motors {
                low: 0,
                high: 65535
            })[1],
            2 * strength(0.98) as u8 + 1
        );
        survives_anything(&[], Switch1::new(0x2009, true));
        survives_anything(&[], Switch1::new(0x2006, false));
    }

    #[test]
    fn the_sensor_points_down_when_the_controller_lies_flat() {
        let mut pad = Switch1::new(0x2009, false);
        let mut r = report(0, MIDDLE, MIDDLE);
        assert_eq!(feed(&mut pad, ms(0), &r).motion, None);
        r[41..43].copy_from_slice(&4096_i16.to_le_bytes()); // z of the newest sample
        r[43..45].copy_from_slice(&1000_i16.to_le_bytes()); // around the long axis
        let motion = feed(&mut pad, ms(15), &r).motion.unwrap();
        assert_eq!(motion.gravity[2], -1.);
        assert!((motion.turning[1] - 61_f32.to_radians()).abs() < 1e-4);
    }
}
