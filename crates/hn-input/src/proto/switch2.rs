//! Nintendo's Switch 2 controllers: Pro Controller, Joy-Con 2 and the GameCube controller, by cable and over Bluetooth.
//! macOS lists none of them as a controller. Both ways carry the same commands and nearly the same reports; by cable the
//! commands have a USB interface of their own.
//!
//! The start-up asks who it is and how its sticks are calibrated, one command after another, turns the parts on, and asks
//! for reports. Over Bluetooth a controller in pairing mode is first given this Mac's address, so that later a press of any
//! button brings it back.
use super::{
    nintendo::{self as n, HIGH_HZ, LOW_HZ, Source, Stick, bands, lights, whole},
    *,
};
use std::collections::VecDeque;

pub const VENDOR: u16 = 0x057e;
/// Nintendo's number in Bluetooth advertisements.
pub const COMPANY: u16 = 0x0553;
const RIGHT: u16 = 0x2066;
const LEFT: u16 = 0x2067;
const PRO: u16 = 0x2069;
const CUBE: u16 = 0x2073;
pub fn is(vendor: u16, product: u16) -> bool {
    vendor == VENDOR && matches!(product, RIGHT | LEFT | PRO | CUBE)
}

/// Bluetooth characteristics: input reports, commands, their answers.
pub const INPUT: &str = "AB7DE9BE-89FE-49AD-828F-118F09DF7FD2";
pub const COMMANDS: &str = "649D4AC9-8EB7-4E6C-AF44-1EA54FE5F005";
pub const ANSWERS: &str = "C765A961-D9D8-4D36-A20A-5315B111836A";
/// Rumble: right and left Joy-Con, Pro, GameCube.
pub const RUMBLES: [&str; 4] = [
    "FA19B0FB-CD1F-46A7-84A1-BBB09E00C149",
    "289326CB-A471-485D-A8F4-240C14F18241",
    "CC483F51-9258-427D-A939-630C31F72B05",
    "3F8FB670-AB25-45BF-B540-38C72834D064",
];
/// The console's own way for commands, and a Joy-Con's own reports: some copies know only these.
pub const CONSOLE_COMMANDS: [&str; 2] = [
    "65A724B3-F1E7-4A61-8078-A342376B27FF",
    "CE49A830-DCED-48AE-931E-C8CF88AADBEA",
];
pub const SIDE_INPUTS: [&str; 2] = [
    "D5A9E01E-2FFC-4CCA-B20C-8B67142BF442",
    "CC1BBBB5-7354-4D32-A716-A81CB241A32A",
];

const MEMORY: u8 = 0x02;
const USB: u8 = 0x03;
const INIT: u8 = 0x07;
const LIGHTS: u8 = 0x09;
const FEATURE: u8 = 0x0c;
const BOND: u8 = 0x15;
const INIT_LATER: u8 = 0x16;
/// Buttons, sticks, sensor, and over Bluetooth battery and compass. With all bits a Joy-Con 2 presses ZL by itself.
const PARTS_BLUETOOTH: u8 = 0xa7;
const PARTS_USB: u8 = 0x27;

const INFO_AT: u32 = 0x1_3000;
const FACTORY_AT: [u32; 2] = [0x1_3080, 0x1_30c0];
const PLAYER_AT: [u32; 2] = [0x1f_c040, 0x1f_c060];
const PLAYER_AT_LATER: u32 = 0x1f_c080;
const SHIPPING_AT: u32 = 0x1f_d000;
const FACTORY_LEN: u8 = 0x31;
const PLAYER_LEN: u8 = 0x0b;

/// What a controller calls out over Bluetooth, after Nintendo's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Advert {
    pub product: u16,
    /// The Mac or Switch 2 it wakes for, lowest byte first. `None`: its round button is held, it wants to be paired.
    pub host: Option<[u8; 6]>,
}
impl Advert {
    /// `data`: all of the manufacturer's data.
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 18 || u16_at(data, 0) != COMPANY || !is(u16_at(data, 5), u16_at(data, 7)) {
            return None;
        }
        let host = <[u8; 6]>::try_from(&data[12..18]).ok()?;
        Some(Self {
            product: u16_at(data, 7),
            host: (host != [0; 6]).then_some(host),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Welcome {
    /// It is calling somebody else, a Switch 2 nearby: left alone.
    No,
    /// It is ours.
    Back,
    Pair,
    /// This Mac's address is unknown, so it plays now and has to be paired again next time.
    Guest,
}
/// `known`: this very controller has played here since the app started.
pub fn welcome(advert: &Advert, this_mac: Option<[u8; 6]>, known: bool) -> Welcome {
    match (advert.host, this_mac) {
        (None, Some(_)) => Welcome::Pair,
        (None, None) => Welcome::Guest,
        (Some(host), Some(mac)) if host == mac => Welcome::Back,
        (Some(_), None) if known => Welcome::Back,
        _ => Welcome::No,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wants {
    Info,
    Shipping,
    Factory(usize),
    Player(usize),
    Nothing,
}
#[derive(Clone, Debug)]
struct Ask {
    command: u8,
    part: u8,
    payload: Vec<u8>,
    wants: Wants,
}
fn ask(command: u8, part: u8, payload: &[u8]) -> Ask {
    Ask {
        command,
        part,
        payload: payload.to_vec(),
        wants: Wants::Nothing,
    }
}

/// How the controller is connected.
pub enum Link {
    Usb,
    Bluetooth {
        welcome: Welcome,
        this_mac: [u8; 6],
        /// Random, fresh for each pairing.
        keys: [[u8; 16]; 2],
        /// It has the console's own way for commands as well.
        console: bool,
    },
}

pub struct Switch2 {
    product: u16,
    link: Link,
    line: VecDeque<Ask>,
    sent: Option<(Duration, u8)>,
    began: Duration,
    /// It has answered anything.
    replied: bool,
    /// Commands go the console's way.
    console: bool,
    ready: Option<Duration>,
    again: u8,
    heard: bool,
    serial: Option<String>,
    sticks: [Stick; 2],
    dead: [f32; 2],
    /// Where the GameCube controller's triggers begin.
    zero: [u8; 2],
    owed: u32,
    counter: u8,
    player: Option<usize>,
    alive: Duration,
    buzz: Buzz,
}

/// The buttons in a Joy-Con's or the Pro Controller's own reports, eight to a byte.
const OWN_RIGHT: [u32; 8] = [n::B, n::A, n::Y, n::X, n::R, n::ZR, n::PLUS, n::RIGHT_STICK];
const OWN_LEFT: [u32; 8] = [
    n::DOWN,
    n::RIGHT,
    n::LEFT,
    n::UP,
    n::L,
    n::ZL,
    n::MINUS,
    n::LEFT_STICK,
];
fn own(byte: u8, order: &[u32]) -> u32 {
    (0..order.len())
        .filter(|i| byte >> i & 1 != 0)
        .fold(0, |all, i| all | order[i])
}

/// A report in the form all of them have in common.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Common {
    buttons: u32,
    sticks: [[u16; 2]; 2],
    motion: Option<[i16; 6]>,
    millivolts: u16,
    pulls: [u8; 2],
}
impl Common {
    fn parse(d: &[u8]) -> Option<Self> {
        // Longer ones on the same channel are sound.
        if !(0x3c..=0x50).contains(&d.len()) {
            return None;
        }
        let motion = std::array::from_fn(|i| i16_at(d, 0x30 + 2 * i));
        Some(Self {
            buttons: u32_at(d, 4),
            sticks: [pair12(&d[10..]), pair12(&d[13..])],
            motion: (motion != [0; 6]).then_some(motion),
            millivolts: u16_at(d, 0x1f),
            pulls: if d.len() >= 0x3e {
                [d[0x3c], d[0x3d]]
            } else {
                [0; 2]
            },
        })
    }
    /// A Joy-Con 2's own report.
    fn side(d: &[u8], right: bool) -> Option<Self> {
        if d.len() < 8 {
            return None;
        }
        let buttons = if right {
            own(d[2], &OWN_RIGHT) | own(d[3], &[n::HOME, 0, 0, 0, 0, 0, n::RIGHT_SR, n::RIGHT_SL])
        } else {
            own(d[2], &OWN_LEFT) | own(d[3], &[n::CAPTURE, 0, 0, 0, 0, 0, n::LEFT_SR, n::LEFT_SL])
        };
        let mut this = Self {
            buttons,
            ..Self::default()
        };
        this.sticks[usize::from(right)] = pair12(&d[5..]);
        Some(this)
    }
    /// The Pro Controller's own report.
    fn pro(d: &[u8]) -> Option<Self> {
        (d.len() >= 11).then(|| Self {
            buttons: own(d[2], &OWN_RIGHT)
                | own(d[3], &OWN_LEFT)
                | own(d[4], &[n::HOME, n::CAPTURE]),
            sticks: [pair12(&d[5..]), pair12(&d[8..])],
            ..Self::default()
        })
    }
}

/// Rumble for one actuator: three samples of 5 ms, each with two bands of ten bits pitch and ten bits strength.
fn samples(motors: Motors, counter: u8) -> [u8; 16] {
    let pitch = |hz: f32| (96. * (hz / 110.).log2() + 333.).round() as u64;
    let [low, high] = bands(motors).map(|v| (v * 1023.).round() as u64);
    let sample = pitch(LOW_HZ) | low << 10 | pitch(HIGH_HZ) << 20 | high << 30;
    let mut block = [0; 16];
    block[0] = 0x40 | 3 << 4 | counter & 0x0f;
    for part in block[1..].as_chunks_mut::<5>().0 {
        part.copy_from_slice(&sample.to_le_bytes()[..5]);
    }
    block
}

impl Switch2 {
    pub fn new(product: u16, link: Link) -> Self {
        Self {
            product,
            link,
            line: VecDeque::new(),
            sent: None,
            began: Duration::ZERO,
            replied: false,
            console: false,
            ready: None,
            again: 0,
            heard: false,
            serial: None,
            sticks: Default::default(),
            dead: [0.; 2],
            zero: [0; 2],
            owed: 0,
            counter: 0,
            player: None,
            alive: Duration::ZERO,
            buzz: Buzz::default(),
        }
    }
    fn usb(&self) -> bool {
        matches!(self.link, Link::Usb)
    }
    fn joy_con(&self) -> bool {
        matches!(self.product, LEFT | RIGHT)
    }

    fn read(&self, at: u32, len: u8, wants: Wants) -> Ask {
        let mut payload = if self.usb() {
            vec![0; 4]
        } else {
            vec![len, 0x7e, 0, 0]
        };
        payload.extend(at.to_le_bytes());
        // By cable the memory comes in blocks of 64.
        let part = if self.usb() { 0x01 } else { 0x04 };
        Ask {
            command: MEMORY,
            part,
            payload,
            wants,
        }
    }
    fn lights(&self) -> Ask {
        let mut payload = vec![0; if self.usb() { 8 } else { 4 }];
        payload[0] = lights(self.player);
        ask(LIGHTS, 0x07, &payload)
    }
    /// The last two commands by cable: which report, and begin. The address of all ones leaves its pairing alone.
    fn begin_reports() -> [Ask; 2] {
        [
            ask(USB, 0x0a, &[5, 0, 0, 0]),
            ask(USB, 0x0d, &[1, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
        ]
    }
    fn introduce(&mut self) {
        self.line.push_back(self.read(INFO_AT, 0x40, Wants::Info));
        if let Link::Bluetooth {
            welcome,
            this_mac,
            keys,
            ..
        } = &self.link
        {
            if *welcome == Welcome::Pair {
                let host = [&[0, 2][..], this_mac, this_mac].concat();
                let key = |k: &[u8; 16]| [&[0][..], k].concat();
                self.line.extend([
                    ask(BOND, 0x01, &host),
                    ask(BOND, 0x04, &key(&keys[0])),
                    ask(BOND, 0x02, &key(&keys[1])),
                    ask(BOND, 0x03, &[0]),
                ]);
            }
            if *welcome != Welcome::Guest {
                self.line
                    .push_back(self.read(SHIPPING_AT, 0x40, Wants::Shipping));
            }
        }
        let sticks = if self.joy_con() { 1 } else { 2 };
        for (stick, factory) in FACTORY_AT.into_iter().enumerate().take(sticks) {
            // The second one's own calibration is in either of two places.
            let (at, len) = match (stick, self.usb()) {
                (0, _) => (PLAYER_AT[0], PLAYER_LEN),
                (_, true) => (PLAYER_AT_LATER, PLAYER_LEN),
                _ => (PLAYER_AT[1], 0x20 + PLAYER_LEN),
            };
            self.line
                .push_back(self.read(factory, FACTORY_LEN, Wants::Factory(stick)));
            self.line
                .push_back(self.read(at, len, Wants::Player(stick)));
        }
        if self.usb() {
            let parts = [PARTS_USB, 0, 0, 0];
            let mut vibration = [0; 20];
            vibration[0] = 0x01;
            vibration[1..9].fill(0xff);
            (vibration[9], vibration[11]) = (0x35, 0x46);
            self.line.extend([
                ask(INIT, 0x01, &[]),
                ask(FEATURE, 0x02, &parts),
                ask(0x11, 0x01, &[]),
                ask(0x0a, 0x08, &vibration),
                ask(FEATURE, 0x04, &parts),
                ask(0x01, 0x0c, &[]),
                ask(0x01, 0x01, &[]),
                ask(0x08, 0x02, &[1, 0, 0, 0]),
            ]);
            self.line.extend(Self::begin_reports());
        } else {
            let parts = [PARTS_BLUETOOTH, 0, 0, 0];
            self.line
                .extend([ask(FEATURE, 0x02, &parts), ask(FEATURE, 0x04, &parts)]);
        }
    }

    fn go_on(&mut self, now: Duration, out: &mut Out) {
        // By cable: three tries of 300 ms. Over Bluetooth, which repeats by itself, one of two seconds.
        let (patience, tries) = if self.usb() { (300, 3) } else { (2000, 1) };
        if let Some((at, tried)) = self.sent {
            if now.saturating_sub(at) < Duration::from_millis(patience) {
                return;
            }
            let copy = matches!(self.link, Link::Bluetooth { console: true, .. })
                && self.joy_con()
                && !self.replied
                && !self.console;
            if copy {
                // It does not know the common way. Nintendo's console has another, and so its own kind of report.
                self.console = true;
                self.sent = None;
                out.send.push(Send::Listen { side: true });
            } else if tried >= tries {
                self.sent = None;
                self.done(None, now, out);
            }
        }
        let Some(ask) = self.line.front() else { return };
        let transport = u8::from(!self.usb());
        let mut bytes = vec![0; if self.console { 17 } else { 0 }];
        bytes.extend([
            ask.command,
            0x91,
            transport,
            ask.part,
            0,
            ask.payload.len() as u8,
            0,
            0,
        ]);
        bytes.extend(&ask.payload);
        if ask.command == LIGHTS {
            self.alive = now;
        }
        self.sent = Some((now, self.sent.map_or(1, |(_, n)| n + 1)));
        out.send.push(Send::Command {
            bytes,
            console: self.console,
        });
    }

    /// The first of the line was answered, or never will be.
    fn done(&mut self, data: Option<&[u8]>, now: Duration, out: &mut Out) {
        let Some(ask) = self.line.pop_front() else {
            return;
        };
        match (ask.wants, data) {
            (Wants::Info, Some(d)) if d.len() >= 22 && u16_at(d, 18) == VENDOR => {
                if is(VENDOR, u16_at(d, 20)) {
                    self.product = u16_at(d, 20);
                }
                // Copies have filler there, which would make them all the same controller.
                let serial = &d[2..16];
                if serial.iter().all(u8::is_ascii_graphic) && serial.iter().any(|b| *b != serial[0])
                {
                    self.serial = Some(String::from_utf8_lossy(serial).into_owned());
                }
                if self.console {
                    // Such a one has no calibration either.
                    self.line.retain(|a| {
                        !matches!(
                            a.wants,
                            Wants::Factory(_) | Wants::Player(_) | Wants::Shipping
                        )
                    });
                    self.sticks.iter_mut().for_each(Stick::typical);
                }
            }
            // Whoever does not say who they are is not played with.
            (Wants::Info, _) => out.gone = true,
            (Wants::Shipping, Some(d)) => {
                // A new controller wakes only for its round button, until a console has started it once.
                if d.len() >= 0x20 && d[..4] == [0; 4] && d[4..].iter().all(|b| *b == 0xff) {
                    self.line
                        .push_front(self.read(SHIPPING_AT, 0x40, Wants::Nothing));
                    self.line.push_front(self::ask(INIT_LATER, 0x01, &[]));
                    self.line.push_front(self::ask(INIT, 0x01, &[]));
                }
            }
            (Wants::Factory(stick), Some(d)) if d.len() >= usize::from(FACTORY_LEN) => {
                let [x, y] = pair12(&d[7..]);
                if d[0] != 0xff && x == y && x != 0xfff {
                    self.dead[stick] = f32::from(x);
                }
                self.calibrate(stick, &d[0x28..], Source::Factory);
            }
            (Wants::Player(stick), Some(d)) => {
                let both = self.usb() && !self.joy_con();
                let mut look = |at: usize, stick: usize| {
                    if let Some([0xb2, 0xa1, own @ ..]) = d.get(at..at + usize::from(PLAYER_LEN)) {
                        self.calibrate(stick, own, Source::Player);
                    }
                };
                if stick == 0 {
                    look(0, 0);
                    if both {
                        look(0x20, 1);
                    }
                } else {
                    look(0x20, 1);
                    look(0, 1);
                }
            }
            (_, None) if ask.command == BOND => self.line.retain(|a| a.command != BOND),
            (_, None) if ask.command == FEATURE && ask.part == 0x04 && !self.usb() => {
                out.gone = true
            }
            _ => {}
        }
        if self.line.is_empty() && self.ready.is_none() && !out.gone {
            self.ready = Some(now);
            if !self.usb() && !self.console {
                out.send.push(Send::Listen { side: false });
            }
            self.line.push_back(self.lights());
        }
    }
    fn calibrate(&mut self, stick: usize, d: &[u8], source: Source) {
        let [middle, above, below] = [0, 3, 6].map(|at| pair12(&d[at..]));
        self.sticks[stick].calibrate(middle, below, above, source);
    }
    /// Its own dead zone as a part of the travel, if it makes sense.
    fn dead(&self, stick: usize) -> f32 {
        let own = self.dead[stick] / self.sticks[stick].travel();
        if (0.03..=0.25).contains(&own) {
            own
        } else {
            0.10
        }
    }

    fn common(&self, r: &[u8]) -> Option<Common> {
        let right = self.product == RIGHT;
        if !self.usb() {
            return if self.console {
                Common::side(r, right)
            } else {
                Common::parse(r)
            };
        }
        // By cable, with the report's number in front. Its own kind comes when the choice of the common one was lost.
        let (number, d) = r.split_first()?;
        match (number, self.product) {
            (5, _) => Common::parse(d),
            (7, LEFT) | (8, RIGHT) => Common::side(d, right),
            (9, PRO) => Common::pro(d),
            _ => None,
        }
    }
    fn input(&mut self, mut c: Common, out: &mut Out) {
        self.heard = true;
        let motion = c.motion.map(|m| {
            let gyro = 0.0607_f32.to_radians();
            Motion {
                gravity: [0, 1, 2].map(|i| f32::from(m[i]) / -4096.),
                turning: [3, 4, 5].map(|i| f32::from(m[i]) * gyro),
            }
        });
        if (2500..5500).contains(&c.millivolts) {
            // Only the voltage is known. A lithium cell is empty at about 3.3 V and full at 4.2 V.
            out.battery = Some(Battery {
                level: ((f32::from(c.millivolts) - 3300.) / 850.).clamp(0., 1.),
                charging: self.usb(),
            });
        }
        if self.joy_con() {
            let right = self.product == RIGHT;
            // Its one stick is calibrated in the first place, and reported on its own side.
            out.half = Some(Half {
                right,
                buttons: c.buttons & if right { n::RIGHT_HALF } else { n::LEFT_HALF },
                stick: self.sticks[0].read(c.sticks[usize::from(right)]),
                rest: self.dead(0),
                motion,
            });
            return;
        }
        let mut pulls = [0.; 2];
        if self.product == CUBE {
            // Its L and R are the click at the end of the triggers; ZL and Z are what others have as L and R.
            let swap = [(n::L, n::ZL), (n::R, n::ZR), (n::ZL, n::L), (n::ZR, n::R)];
            let old = c.buttons;
            c.buttons &= !(n::L | n::R | n::ZL | n::ZR);
            for (from, to) in swap {
                if old & from != 0 {
                    c.buttons |= to;
                }
            }
            for (i, pull) in pulls.iter_mut().enumerate() {
                let v = c.pulls[i];
                let zero = &mut self.zero[i];
                if v != 0 && v < 100 && (*zero == 0 || v < *zero) {
                    *zero = v;
                }
                *pull = (f32::from(v.saturating_sub(*zero)) / f32::from(232 - *zero)).min(1.);
            }
        }
        let [left, right] = [0, 1].map(|s| self.sticks[s].read(c.sticks[s]));
        let mut pad = whole(c.buttons, left, right);
        pad.left_trigger = pad.left_trigger.max(pulls[0]);
        pad.right_trigger = pad.right_trigger.max(pulls[1]);
        out.pad = Some(pad);
        out.motion = motion;
    }

    fn rumble_packet(&mut self, motors: Motors) -> Vec<u8> {
        self.counter = self.counter.wrapping_add(1);
        let mut p = vec![0; if self.usb() { 64 } else { 33 }];
        if self.product == CUBE {
            // One motor, on or off: on for a share of the packets.
            let strength = (share(motors.low).max(share(motors.high)) * 1023.) as u32;
            self.owed += strength;
            p[0] = if self.usb() { 3 } else { 0 };
            p[1] = 0x50 | self.counter & 0x0f;
            p[2] = if strength == 0 {
                self.owed = 0;
                2 // brake
            } else if self.owed >= 1023 {
                self.owed -= 1023;
                1
            } else {
                0
            };
            return p;
        }
        let block = samples(motors, self.counter);
        p[1..17].copy_from_slice(&block);
        p[0] = match (self.usb(), self.product) {
            (false, _) => 0,
            (true, PRO) => 2,
            (true, _) => 1,
        };
        // A Joy-Con by cable has room for one.
        if p[0] != 1 {
            p[17..33].copy_from_slice(&block);
        }
        p
    }
}

impl Driver for Switch2 {
    fn start(&mut self, now: Duration, out: &mut Out) {
        self.began = now;
        self.introduce();
        self.go_on(now, out);
    }
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        if self.ready.is_some()
            && let Some(common) = self.common(r)
        {
            self.input(common, out);
        }
    }
    fn answer(&mut self, now: Duration, d: &[u8], out: &mut Out) {
        let (Some(ask), Some(_)) = (self.line.front(), self.sent) else {
            return;
        };
        if d.len() < 8 || d[0] != ask.command || !matches!(d[1], 1 | 2) {
            return;
        }
        let mut data = None;
        if ask.command == MEMORY {
            // Eight bytes of frame, eight that repeat the question, then the memory.
            let len = if self.usb() {
                0x40
            } else {
                usize::from(ask.payload[0])
            };
            let asked = if self.usb() {
                d.get(12..16) == ask.payload.get(4..8)
            } else {
                true
            };
            if d.len() < 16 + len || usize::from(d[8]) != len || !asked {
                return;
            }
            data = Some(d[16..16 + len].to_vec());
        } else if self.usb() && d[3] != ask.part {
            return;
        }
        self.replied = true;
        self.sent = None;
        self.done(Some(data.as_deref().unwrap_or(&[])), now, out);
        if !out.gone {
            self.go_on(now, out);
        }
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        let since = |t: Duration| now.saturating_sub(t);
        match self.ready {
            None if since(self.began) > Duration::from_secs(20) => {
                out.gone = true;
                return;
            }
            // By cable it can miss the start.
            Some(at)
                if self.usb()
                    && !self.heard
                    && self.line.is_empty()
                    && since(at) > Duration::from_millis(1500) =>
            {
                if self.again == 3 {
                    out.gone = true;
                    return;
                }
                self.again += 1;
                self.ready = Some(now);
                self.line.extend(Self::begin_reports());
            }
            // Over Bluetooth it hangs up after ten seconds without a word.
            Some(_)
                if !self.usb()
                    && self.line.is_empty()
                    && since(self.alive) >= Duration::from_secs(1) =>
            {
                self.line.push_back(self.lights());
            }
            _ => {}
        }
        self.go_on(now, out);
        if out.gone || self.ready.is_none() {
            return;
        }
        // A packet lasts 15 ms, so a buzz needs every one.
        if let Some(motors) = self.buzz.due(now, Duration::ZERO) {
            let packet = self.rumble_packet(motors);
            out.send.push(Send::Newest(packet));
        }
    }
    fn busy(&self) -> bool {
        !self.line.is_empty() || self.buzz.busy()
    }
    fn seat(&mut self, player: Option<usize>, _: &mut Out) {
        self.player = player;
        if self.ready.is_some() {
            self.line.push_back(self.lights());
        }
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        if self.ready.is_some() {
            let packet = self.rumble_packet(Motors::default());
            out.send.push(Send::Report(packet));
        }
    }
    fn kind(&self) -> Kind {
        Kind::from_device(VENDOR, self.product, "", true)
    }
    fn rest(&self) -> [f32; 2] {
        [self.dead(0), self.dead(1)]
    }
    fn id(&self) -> Option<String> {
        self.serial.clone()
    }
    fn heard(&self) -> bool {
        self.heard
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};
    use crate::button;

    const MAC: [u8; 6] = [6, 5, 4, 3, 2, 1];
    fn bluetooth(product: u16, welcome: Welcome) -> Switch2 {
        let keys = [[7; 16], [8; 16]];
        Switch2::new(
            product,
            Link::Bluetooth {
                welcome,
                this_mac: MAC,
                keys,
                console: true,
            },
        )
    }
    fn pack(v: [u16; 2]) -> [u8; 3] {
        [v[0] as u8, (v[0] >> 8 | v[1] << 4) as u8, (v[1] >> 4) as u8]
    }
    fn calibration(middle: u16, above: u16, below: u16) -> Vec<u8> {
        [middle, above, below]
            .iter()
            .flat_map(|v| pack([*v; 2]))
            .collect()
    }

    /// A made-up controller's memory.
    struct Memory {
        product: u16,
        own: bool,
        new: bool,
    }
    impl Memory {
        fn at(&self, address: u32) -> u8 {
            let block = |start: u32, data: &[u8]| {
                usize::try_from(address.wrapping_sub(start))
                    .ok()
                    .and_then(|i| data.get(i).copied())
            };
            let mut info = b"??HEW10012345678??".to_vec();
            info.extend(VENDOR.to_le_bytes());
            info.extend(self.product.to_le_bytes());
            let mut factory = vec![1; 0x28];
            factory[7..10].copy_from_slice(&pack([150, 150]));
            factory.extend(calibration(2000, 1500, 1500));
            let mut own = vec![0xb2, 0xa1];
            own.extend(calibration(2100, 1000, 1000));
            let mut found = block(INFO_AT, &info);
            for at in FACTORY_AT {
                found = found.or_else(|| block(at, &factory));
            }
            if self.own {
                found = found.or_else(|| block(PLAYER_AT_LATER, &own));
            }
            if self.new {
                found = found.or_else(|| block(SHIPPING_AT, &[0; 4]));
            }
            found.unwrap_or(0xff)
        }
    }
    /// Plays the controller's part. Returns every command, as command and part, and what else was sent.
    fn talk(
        pad: &mut Switch2,
        memory: &Memory,
        console_only: bool,
    ) -> (Vec<(u8, u8)>, Vec<Send>, Duration) {
        let (mut out, mut now) = (Out::default(), ms(0));
        let (mut asked, mut others) = (vec![], vec![]);
        pad.start(now, &mut out);
        while pad.busy() {
            assert!(now < ms(30_000) && !out.gone);
            for send in std::mem::take(&mut out.send) {
                let Send::Command { bytes, console } = send else {
                    others.push(send);
                    continue;
                };
                let c = if console { &bytes[17..] } else { &bytes[..] };
                assert_eq!((c[1], usize::from(c[5])), (0x91, c.len() - 8));
                assert_eq!(c[2], u8::from(!pad.usb()));
                asked.push((c[0], c[3]));
                if console_only && !console {
                    continue;
                }
                let mut answer = vec![c[0], 1, c[2], c[3], 0, 0, 0, 0];
                if c[0] == MEMORY {
                    let len = if pad.usb() { 0x40 } else { c[8] };
                    let at = u32_at(c, 12);
                    answer.extend([len, 0x7e, 0, 0]);
                    answer.extend(at.to_le_bytes());
                    answer.extend((0..u32::from(len)).map(|i| memory.at(at + i)));
                }
                pad.answer(now, &answer, &mut out);
            }
            now += ms(15);
            pad.tick(now, &mut out);
        }
        (asked, others, now)
    }
    fn memory(product: u16) -> Memory {
        Memory {
            product,
            own: false,
            new: false,
        }
    }
    fn report(buttons: u32, left: [u16; 2], right: [u16; 2]) -> Vec<u8> {
        let mut r = vec![0; 63];
        r[4..8].copy_from_slice(&(buttons | 0xe000_0000).to_le_bytes());
        r[10..13].copy_from_slice(&pack(left));
        r[13..16].copy_from_slice(&pack(right));
        r
    }

    #[test]
    fn a_pro_controller_is_paired_over_bluetooth_and_read() {
        let mut pad = bluetooth(PRO, Welcome::Pair);
        assert!(
            feed(&mut pad, ms(0), &report(0, [2048; 2], [2048; 2]))
                .pad
                .is_none()
        );
        let (asked, others, now) = talk(
            &mut pad,
            &Memory {
                own: true,
                ..memory(PRO)
            },
            false,
        );
        assert_eq!(
            asked,
            [
                (MEMORY, 4),
                (BOND, 1),
                (BOND, 4),
                (BOND, 2),
                (BOND, 3),
                (MEMORY, 4),
                (MEMORY, 4),
                (MEMORY, 4),
                (MEMORY, 4),
                (MEMORY, 4),
                (FEATURE, 2),
                (FEATURE, 4),
                (LIGHTS, 7)
            ]
        );
        assert_eq!(others, [Send::Listen { side: false }]);
        assert_eq!(pad.id().as_deref(), Some("HEW10012345678"));
        // The right stick was calibrated by its player; both dead zones are the controller's own.
        assert_eq!(pad.rest(), [0.1, 0.15]);
        let mut r = report(n::B | n::ZR, [2000, 3500], [1600, 2100]);
        r[0x1f..0x21].copy_from_slice(&4150_u16.to_le_bytes());
        r[0x34..0x36].copy_from_slice(&4096_i16.to_le_bytes());
        let out = feed(&mut pad, now, &r);
        let got = out.pad.unwrap();
        assert_eq!((got.buttons, got.right_trigger), (button::A, 1.));
        assert_eq!((got.left, got.right), ([0., 1.], [-0.5, 0.]));
        assert_eq!(out.motion.unwrap().gravity[2], -1.);
        assert_eq!(
            out.battery,
            Some(Battery {
                level: 1.,
                charging: false
            })
        );
        assert!(feed(&mut pad, now, &[0; 120]).pad.is_none()); // sound
    }

    #[test]
    fn by_cable_with_blocks_of_memory_and_a_start() {
        let mut pad = Switch2::new(PRO, Link::Usb);
        let (asked, others, now) = talk(
            &mut pad,
            &Memory {
                own: true,
                ..memory(PRO)
            },
            false,
        );
        assert_eq!(asked[..5], [(MEMORY, 1); 5]);
        assert_eq!(
            asked[asked.len() - 3..],
            [(USB, 0x0a), (USB, 0x0d), (LIGHTS, 7)]
        );
        assert!(others.is_empty());
        let mut r = vec![5];
        r.extend(report(n::A | n::HOME, [2000; 2], [2100, 3100]));
        let got = feed(&mut pad, now, &r).pad.unwrap();
        assert_eq!(
            (got.buttons, got.right),
            (button::B | button::GUIDE, [0., 1.])
        );
        // Its own report.
        let mut r = vec![0; 64];
        (r[0], r[3], r[4], r[5]) = (9, 0b10_0001, 0b1000, 1);
        r[6..9].copy_from_slice(&pack([2000; 2]));
        r[9..12].copy_from_slice(&pack([2100; 2]));
        let got = feed(&mut pad, now, &r).pad.unwrap();
        assert_eq!(
            (got.buttons, got.right_trigger),
            (button::A | button::UP | button::GUIDE, 1.)
        );
    }

    #[test]
    fn by_cable_the_start_is_repeated_and_then_given_up() {
        let mut pad = Switch2::new(LEFT, Link::Usb);
        let (_, _, mut now) = talk(&mut pad, &memory(LEFT), false);
        let mut starts = 0;
        for _ in 0..4000 {
            let mut out = Out::default();
            now += ms(15);
            pad.tick(now, &mut out);
            for send in std::mem::take(&mut out.send) {
                let Send::Command { bytes, .. } = send else {
                    panic!()
                };
                starts += u8::from(bytes[..4] == [USB, 0x91, 0, 0x0d]);
                pad.answer(now, &[bytes[0], 1, 0, bytes[3], 0, 0, 0, 0], &mut out);
            }
            if out.gone {
                assert_eq!(starts, 3);
                return;
            }
        }
        panic!("it never gave up");
    }

    #[test]
    fn joy_cons_and_a_copy_that_knows_only_the_consoles_way() {
        for (product, copy) in [(LEFT, false), (RIGHT, false), (LEFT, true), (RIGHT, true)] {
            let mut pad = bluetooth(product, Welcome::Back);
            let (asked, others, now) = talk(&mut pad, &memory(product), copy);
            assert_eq!(others, [Send::Listen { side: copy }]);
            assert_eq!(
                asked.iter().filter(|a| a.0 == MEMORY).count(),
                if copy { 2 } else { 4 }
            );
            let right = product == RIGHT;
            let r = if copy {
                let mut r = vec![0; 63];
                (r[2], r[3]) = (0b1, 0b100_0001);
                r[5..8].copy_from_slice(&pack([3248, 2048]));
                r
            } else {
                let all = report(0xff_ffff, [3500, 2000], [2000, 500]);
                let half = feed(&mut pad, now, &all).half.unwrap();
                assert_eq!(half.stick, if right { [0., -1.] } else { [1., 0.] });
                assert_eq!(half.rest, 0.1);
                report(
                    if right { 0x1014 } else { 0x11_2000 },
                    [3500, 2000],
                    [3500, 2000],
                )
            };
            let half = feed(&mut pad, now, &r).half.unwrap();
            assert_eq!((half.right, half.stick), (right, [1., 0.]));
            let expect = if right {
                n::B | n::HOME | n::RIGHT_SR
            } else {
                n::DOWN | n::CAPTURE | n::LEFT_SR
            };
            assert_eq!(half.buttons, expect);
        }
    }

    #[test]
    fn a_new_controller_is_started_as_a_console_does() {
        let mut pad = bluetooth(PRO, Welcome::Back);
        let (asked, ..) = talk(
            &mut pad,
            &Memory {
                new: true,
                ..memory(PRO)
            },
            false,
        );
        assert_eq!(
            asked[1..5],
            [(MEMORY, 4), (INIT, 1), (INIT_LATER, 1), (MEMORY, 4)]
        );
        // A guest is not written to.
        let mut pad = bluetooth(PRO, Welcome::Guest);
        let (asked, ..) = talk(
            &mut pad,
            &Memory {
                new: true,
                ..memory(PRO)
            },
            false,
        );
        assert!(asked.iter().all(|a| a.0 != BOND && a.0 != INIT));
    }

    #[test]
    fn silence_is_the_end_and_a_word_a_second_keeps_it() {
        let mut pad = bluetooth(PRO, Welcome::Back);
        pad.start(ms(0), &mut Out::default());
        let mut out = Out::default();
        pad.tick(ms(2000), &mut out);
        assert!(out.gone);
        let mut pad = bluetooth(PRO, Welcome::Back);
        let (_, _, now) = talk(&mut pad, &memory(PRO), false);
        // The word is its lights. One that waits for a place never shows a player's.
        let sent = ticked(&mut pad, now + ms(1100));
        assert!(
            matches!(&sent[..], [Send::Command { bytes, .. }] if bytes[..4] == [LIGHTS, 0x91, 1, 7] && bytes[8] == 0xf0)
        );
    }

    #[test]
    fn who_is_welcome() {
        let mut data = vec![0; 26];
        data[..2].copy_from_slice(&COMPANY.to_le_bytes());
        data[5..7].copy_from_slice(&VENDOR.to_le_bytes());
        data[7..9].copy_from_slice(&PRO.to_le_bytes());
        let pairing = Advert::parse(&data).unwrap();
        assert_eq!(
            pairing,
            Advert {
                product: PRO,
                host: None
            }
        );
        data[12..18].copy_from_slice(&MAC);
        let calling = Advert::parse(&data).unwrap();
        assert_eq!(calling.host, Some(MAC));
        assert_eq!(welcome(&pairing, Some(MAC), false), Welcome::Pair);
        assert_eq!(welcome(&pairing, None, false), Welcome::Guest);
        assert_eq!(welcome(&calling, Some(MAC), false), Welcome::Back);
        // A Switch 2 in the next room.
        assert_eq!(welcome(&calling, Some([9; 6]), true), Welcome::No);
        assert_eq!(welcome(&calling, None, false), Welcome::No);
        assert_eq!(welcome(&calling, None, true), Welcome::Back);
        assert_eq!(Advert::parse(&data[..17]), None);
        data[7] = 0;
        assert_eq!(Advert::parse(&data), None);
    }

    #[test]
    fn the_gamecube_controllers_triggers() {
        let mut pad = Switch2::new(CUBE, Link::Usb);
        let (_, _, now) = talk(&mut pad, &memory(CUBE), false);
        let mut read = |bits, pulls: [u8; 2]| {
            let mut r = vec![5];
            r.extend(report(bits, [2000; 2], [2000; 2]));
            r[0x3d..0x3f].copy_from_slice(&pulls);
            feed(&mut pad, now, &r).pad.unwrap()
        };
        assert_eq!(read(0, [32, 32]).left_trigger, 0.);
        assert_eq!(read(0, [132, 232]).left_trigger, 0.5);
        let got = read(n::ZR | n::L, [32, 232]);
        assert_eq!(
            (got.buttons, got.left_trigger, got.right_trigger),
            (button::RIGHT_SHOULDER, 1., 1.)
        );
        // Its motor is on for half of the packets at half strength.
        pad.rumble(Motors {
            low: 32768,
            high: 0,
        });
        let on = (0..100)
            .filter(|_| {
                pad.rumble_packet(Motors {
                    low: 32768,
                    high: 0,
                })[2]
                    == 1
            })
            .count();
        assert!((49..=50).contains(&on));
        assert_eq!(pad.rumble_packet(Motors::default())[2], 2);
    }

    #[test]
    fn rumble_packets() {
        let mut pad = bluetooth(PRO, Welcome::Back);
        let (_, _, now) = talk(&mut pad, &memory(PRO), false);
        pad.rumble(Motors {
            low: 65535,
            high: 0,
        });
        for t in [0, 15, 30] {
            let sent = ticked(&mut pad, now + ms(t));
            let [Send::Newest(p)] = &sent[..] else {
                panic!("{sent:?}")
            };
            assert_eq!((p.len(), p[0], p[1] & 0xf0), (33, 0, 0x70));
            assert_eq!(p[1..17], p[17..33]);
            let sample = u64::from(u32_at(p, 2)) | u64::from(p[6]) << 32;
            // 96 steps an octave, 110 Hz at 333.
            assert_eq!(
                (sample & 0x3ff, sample >> 20 & 0x3ff, sample >> 30),
                (385, 481, 0)
            );
            assert_eq!(sample >> 10 & 0x3ff, 1003);
        }
        let mut joy = Switch2::new(LEFT, Link::Usb);
        let p = joy.rumble_packet(Motors { low: 9, high: 9 });
        assert_eq!((p.len(), p[0], &p[17..]), (64, 1, &[0; 47][..]));
        survives_anything(|| Box::new(Switch2::new(PRO, Link::Usb)));
        survives_anything(|| Box::new(bluetooth(RIGHT, Welcome::Pair)));
    }
}
