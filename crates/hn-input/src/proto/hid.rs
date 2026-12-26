//! Any other gamepad, from what its own report descriptor says: which bits are buttons, a hat, sticks and triggers. For
//! controllers Apple's framework does not list, such as an 8BitDo in its own mode.
//!
//! A descriptor does not say what is printed on a button, only its number, so the numbering is 8BitDo's unless the
//! controller is known to have another one.
use super::*;
use crate::button;

/// Usage pages.
const DESKTOP: u16 = 0x01;
const SIMULATION: u16 = 0x02;
const BUTTONS: u16 = 0x09;
const CONSUMER: u16 = 0x0c;

#[derive(Clone, Debug, PartialEq)]
struct Field {
    report: u8,
    bit: usize,
    bits: usize,
    min: i32,
    max: i32,
    page: u16,
    usage: u16,
    /// The value is the number of the one that is on, counted from `usage`.
    list: bool,
}
impl Field {
    fn raw(&self, data: &[u8]) -> Option<i32> {
        if self.bit + self.bits > data.len() * 8 {
            return None;
        }
        let mut v = 0_u64;
        for (i, byte) in data[self.bit / 8..].iter().take(5).enumerate() {
            v |= u64::from(*byte) << (8 * i);
        }
        let v = (v >> (self.bit % 8)) as u32 & (u32::MAX >> (32 - self.bits));
        // Signed when its range is.
        let shift = 32 - self.bits;
        Some(if self.min < 0 {
            (v << shift) as i32 >> shift
        } else {
            v as i32
        })
    }
    /// -1 to 1 over its range.
    fn share(&self, data: &[u8]) -> Option<f32> {
        let (v, min, max) = (
            f64::from(self.raw(data)?),
            f64::from(self.min),
            f64::from(self.max),
        );
        Some(if max > min {
            ((v - min) / (max - min) * 2. - 1.).clamp(-1., 1.) as f32
        } else {
            0.
        })
    }
}

/// What a report descriptor declares.
#[derive(Clone, Debug, Default)]
pub struct Descriptor {
    fields: Vec<Field>,
    /// Reports have their number in front.
    numbered: bool,
    /// Top-level collections, as page and usage.
    pub collections: Vec<(u16, u16)>,
    /// Nintendo's reports: 0x3f with buttons, 0x21, 0x30, and output 0x01.
    nintendo: u8,
}

impl Descriptor {
    pub fn parse(d: &[u8]) -> Self {
        #[derive(Clone, Default)]
        struct Global {
            page: u16,
            min: i32,
            max: i32,
            bits: usize,
            count: usize,
            report: u8,
        }
        let mut this = Self::default();
        let mut g = Global::default();
        let mut stack = vec![];
        let mut usages: Vec<(u16, u16)> = vec![];
        let mut range = (0, 0);
        let mut used = [0_usize; 256];
        let (mut depth, mut gamepad) = (0, false);
        let mut at = 0;
        while at < d.len() {
            let head = d[at];
            if head == 0xfe {
                at += 3 + usize::from(d.get(at + 1).copied().unwrap_or(0));
                continue;
            }
            let size = [0, 1, 2, 4][usize::from(head & 3)];
            let Some(data) = d.get(at + 1..at + 1 + size) else {
                break;
            };
            at += 1 + size;
            let unsigned = data.iter().rev().fold(0_u32, |v, b| v << 8 | u32::from(*b));
            let signed = match size {
                1 => i32::from(unsigned as i8),
                2 => i32::from(unsigned as i16),
                _ => unsigned as i32,
            };
            let usage = if size == 4 {
                ((unsigned >> 16) as u16, unsigned as u16)
            } else {
                (g.page, unsigned as u16)
            };
            match head & 0xfc {
                0x04 => g.page = unsigned as u16,
                0x14 => g.min = signed,
                0x24 => {
                    // Many makers write 65535 where the rules want it longer: it then reads as -1.
                    g.max = if signed < g.min {
                        unsigned as i32
                    } else {
                        signed
                    };
                }
                0x74 => g.bits = unsigned as usize,
                0x84 => {
                    g.report = unsigned as u8;
                    this.numbered = true;
                }
                0x94 => g.count = unsigned as usize,
                0xa4 if stack.len() < 16 => stack.push(g.clone()),
                0xb4 => g = stack.pop().unwrap_or(g),
                0x08 => usages.push(usage),
                0x18 => range.0 = usage.1,
                0x28 => {
                    range.1 = usage.1;
                    // A descriptor may claim 65536 of them; a report cannot hold that many.
                    usages.extend((range.0..=range.1).take(256).map(|u| (usage.0, u)));
                }
                0xa0 => {
                    if depth == 0 {
                        let top = usages.first().copied().unwrap_or_default();
                        this.collections.push(top);
                        gamepad = matches!(top, (DESKTOP, 4 | 5));
                    }
                    depth += 1;
                    usages.clear();
                }
                0xc0 => {
                    depth = usize::saturating_sub(depth, 1);
                    usages.clear();
                }
                0x80 => {
                    let start = &mut used[usize::from(g.report)];
                    let page = usages.first().map_or(g.page, |u| u.0);
                    this.nintendo |= match (g.report, page) {
                        (0x3f, BUTTONS) => 1,
                        (0x21, _) => 2,
                        (0x30, _) => 4,
                        _ => 0,
                    };
                    let list = unsigned & 2 == 0;
                    let constant = unsigned & 1 != 0;
                    let fits = (1..=32).contains(&g.bits) && g.count <= 1024;
                    if fits && !constant && gamepad && !usages.is_empty() {
                        for i in 0..g.count.min(256) {
                            let (page, usage) = if list {
                                usages[0]
                            } else {
                                usages[i.min(usages.len() - 1)]
                            };
                            this.fields.push(Field {
                                report: g.report,
                                bit: *start + i * g.bits,
                                bits: g.bits,
                                min: g.min,
                                max: g.max,
                                page,
                                usage,
                                list,
                            });
                        }
                    }
                    if g.bits <= 1024 && g.count <= 65536 {
                        *start += g.bits * g.count;
                    }
                    usages.clear();
                }
                0x90 => {
                    if g.report == 0x01 {
                        this.nintendo |= 8;
                    }
                    usages.clear();
                }
                0xb0 => usages.clear(),
                _ => {}
            }
        }
        this
    }
    pub fn is_gamepad(&self) -> bool {
        self.collections
            .iter()
            .any(|c| matches!(c, (DESKTOP, 4 | 5)))
    }
    /// It says that it can speak as a Switch controller does: [`switch1`] reads it better.
    pub fn speaks_nintendo(&self) -> bool {
        self.nintendo == 15
    }
    fn has(&self, page: u16, usage: u16) -> bool {
        self.fields
            .iter()
            .any(|f| (f.page, f.usage) == (page, usage))
    }
}

/// A hat's eight directions, up first and then clockwise. Anything else is its middle.
pub fn hat(direction: i32) -> u16 {
    use button::*;
    [
        UP,
        UP | RIGHT,
        RIGHT,
        RIGHT | DOWN,
        DOWN,
        DOWN | LEFT,
        LEFT,
        LEFT | UP,
    ]
    .get(usize::try_from(direction).unwrap_or(usize::MAX))
    .copied()
    .unwrap_or(0)
}

/// An axis nobody calibrated: it rests where it is first, and its reach grows with what it shows.
#[derive(Clone, Copy, Debug)]
pub struct Drift {
    middle: Option<f32>,
    reach: [f32; 2],
}
impl Default for Drift {
    fn default() -> Self {
        Self {
            middle: None,
            reach: [0.7; 2],
        }
    }
}
impl Drift {
    pub fn read(&mut self, v: f32) -> f32 {
        // Too far out to be at rest: somebody holds it.
        let middle = *self
            .middle
            .get_or_insert(if v.abs() < 0.25 { v } else { 0. });
        let off = v - middle;
        let reach = &mut self.reach[usize::from(off > 0.)];
        *reach = reach.max(off.abs());
        off / *reach
    }
}

/// Which number each button has, in the order of [`PLACES`]. 0: none.
type Numbers = [u16; 13];
const LEFT_PULL: u32 = 1 << 16;
const RIGHT_PULL: u32 = 1 << 17;
const PLACES: [u32; 13] = [
    button::A as u32,
    button::B as u32,
    button::X as u32,
    button::Y as u32,
    button::LEFT_SHOULDER as u32,
    button::RIGHT_SHOULDER as u32,
    LEFT_PULL,
    RIGHT_PULL,
    button::BACK as u32,
    button::START as u32,
    button::LEFT_THUMB as u32,
    button::RIGHT_THUMB as u32,
    button::GUIDE as u32,
];
const EIGHT_BIT_DO: Numbers = [1, 2, 4, 5, 7, 8, 9, 10, 11, 12, 14, 15, 13];
const NINTENDO: Numbers = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
const SWITCH_WIRED: Numbers = [2, 3, 1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
const XBOX_360: Numbers = [1, 2, 3, 4, 5, 6, 0, 0, 10, 9, 7, 8, 11];

pub struct Hid {
    descriptor: Descriptor,
    kind: Kind,
    numbers: Numbers,
    /// The two triggers are where others have the right stick.
    xbox: bool,
    raw_sticks: Option<[Drift; 4]>,
    /// The axes and buttons of the last reports: a controller may send its parts in several.
    axes: [f32; 6],
    pulls: [f32; 2],
    held: Vec<(u8, u32)>,
    heard: bool,
}
impl Hid {
    pub fn new(vendor: u16, product: u16, name: &str, descriptor: Descriptor) -> Self {
        let simple = descriptor.nintendo & 1 != 0;
        let has_all = |usages: &[u16]| usages.iter().all(|&u| descriptor.has(DESKTOP, u));
        let xbox = (vendor, product) == (0x045e, 0x028e)
            && has_all(&[0x30, 0x31, 0x32, 0x33, 0x34, 0x35])
            && !descriptor.has(SIMULATION, 0xc4)
            && !descriptor.has(SIMULATION, 0xc5);
        // HORI's, PDP's and PowerA's wired controllers for the Switch.
        let wired = matches!(
            (vendor, product),
            (0x0f0d, 0x00f0 | 0x00c1) | (0x0e6f, 0x0185) | (0x20d6, 0xa711)
        );
        Self {
            kind: Kind::from_device(vendor, product, name, simple || wired),
            numbers: match () {
                _ if simple => NINTENDO,
                _ if xbox => XBOX_360,
                _ if wired => SWITCH_WIRED,
                _ => EIGHT_BIT_DO,
            },
            xbox,
            raw_sticks: simple.then(Default::default),
            axes: [0.; 6],
            pulls: [0.; 2],
            held: vec![],
            descriptor,
            heard: false,
        }
    }

    /// Returns false for a report that says nothing about the gamepad.
    fn take(&mut self, number: u8, data: &[u8]) -> bool {
        let (mut bits, mut any) = (0, false);
        for f in self.descriptor.fields.iter().filter(|f| f.report == number) {
            let Some(raw) = f.raw(data) else { continue };
            any = true;
            match (f.page, f.usage) {
                (BUTTONS, first) => {
                    let usage = if f.list {
                        (raw >= f.min && raw <= f.max)
                            .then(|| i64::from(first) + i64::from(raw) - i64::from(f.min))
                    } else {
                        (raw != 0).then_some(i64::from(first))
                    };
                    let Some(usage) = usage.filter(|&u| u > 0) else {
                        continue;
                    };
                    if let Some(i) = self.numbers.iter().position(|&n| i64::from(n) == usage) {
                        bits |= PLACES[i];
                    } else if self.xbox && (12..=15).contains(&usage) {
                        bits |= 1 << (usage - 12); // up, down, left, right, as XInput has them
                    }
                }
                (DESKTOP, 0x39) => bits |= u32::from(hat(raw.wrapping_sub(f.min))),
                (DESKTOP, usage @ 0x90..=0x93) if raw != 0 => {
                    bits |= u32::from(
                        [button::UP, button::DOWN, button::RIGHT, button::LEFT]
                            [usize::from(usage - 0x90)],
                    );
                }
                (DESKTOP, usage @ 0x30..=0x35) => {
                    self.axes[usize::from(usage - 0x30)] = f.share(data).unwrap_or(0.);
                }
                (SIMULATION, 0xc5) => self.pulls[0] = f.share(data).map_or(0., |v| (v + 1.) / 2.),
                (SIMULATION, 0xc4) => self.pulls[1] = f.share(data).map_or(0., |v| (v + 1.) / 2.),
                (CONSUMER, 0x224) if raw != 0 => bits |= u32::from(button::BACK),
                _ => {}
            }
        }
        match self.held.iter_mut().find(|(n, _)| *n == number) {
            Some(held) => held.1 = bits,
            None if any => self.held.push((number, bits)),
            None => {}
        }
        any
    }
    fn pad(&mut self) -> RawPad {
        let bits = self.held.iter().fold(0, |all, (_, b)| all | b);
        let [x, y, z, rx, ry, rz] = self.axes;
        let mut pulls = self.pulls;
        let mut sticks = if self.xbox {
            pulls = [(z + 1.) / 2., (rz + 1.) / 2.];
            [x, y, rx, ry]
        } else if self.descriptor.has(DESKTOP, 0x32) {
            [x, y, z, rz]
        } else {
            [x, y, rx, ry]
        };
        if let Some(drift) = &mut self.raw_sticks {
            sticks = std::array::from_fn(|i| drift[i].read(sticks[i]));
        }
        let pull = |value: f32, bit| if bits & bit != 0 { 1. } else { value };
        RawPad {
            buttons: bits as u16,
            left: [sticks[0], -sticks[1]],
            right: [sticks[2], -sticks[3]],
            left_trigger: pull(pulls[0], LEFT_PULL),
            right_trigger: pull(pulls[1], RIGHT_PULL),
        }
    }
}
impl Driver for Hid {
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        let (number, data) = match r {
            [number, data @ ..] if self.descriptor.numbered => (*number, data),
            data => (0, data),
        };
        if self.take(number, data) {
            self.heard = true;
            out.pad = Some(self.pad());
        }
    }
    fn kind(&self) -> Kind {
        self.kind
    }
    fn can_rumble(&self) -> bool {
        false
    }
    fn rest(&self) -> [f32; 2] {
        [0.12; 2]
    }
    fn heard(&self) -> bool {
        self.heard
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    /// An 8BitDo Ultimate 2C's kind of descriptor: 16 buttons, a hat, four 8-bit axes, brake and accelerator.
    pub const PAD: &[u8] = &[
        0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x03, // gamepad, report 3
        0x05, 0x09, 0x19, 0x01, 0x29, 0x10, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x10, 0x81,
        0x02, // buttons
        0x05, 0x01, 0x09, 0x39, 0x15, 0x00, 0x25, 0x07, 0x75, 0x04, 0x95, 0x01, 0x81,
        0x42, // hat
        0x75, 0x04, 0x95, 0x01, 0x81, 0x03, // four bits of nothing
        0x09, 0x30, 0x09, 0x31, 0x09, 0x32, 0x09, 0x35, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x04,
        0x81, 0x02, // sticks
        0x05, 0x02, 0x09, 0xc5, 0x09, 0xc4, 0x95, 0x02, 0x81, 0x02, // triggers
        0xc0,
    ];

    fn pad() -> Hid {
        Hid::new(0x2dc8, 0x301b, "8BitDo Ultimate 2C", Descriptor::parse(PAD))
    }
    fn read(pad: &mut Hid, r: &[u8]) -> RawPad {
        feed(pad, ms(0), r).pad.unwrap()
    }

    #[test]
    fn an_8bitdo_is_read_as_its_descriptor_says() {
        let d = Descriptor::parse(PAD);
        assert!(d.is_gamepad() && d.numbered && !d.speaks_nintendo());
        assert_eq!(d.fields.len(), 16 + 1 + 4 + 2);
        let mut p = pad();
        assert_eq!(p.kind(), Kind::Generic);
        use button::*;
        let expect = [
            A,
            B,
            0,
            X,
            Y,
            0,
            LEFT_SHOULDER,
            RIGHT_SHOULDER,
            0,
            0,
            BACK,
            START,
            GUIDE,
            LEFT_THUMB,
            RIGHT_THUMB,
            0,
        ];
        for (bit, button) in expect.into_iter().enumerate() {
            let [low, high] = (1_u16 << bit).to_le_bytes();
            let got = read(&mut p, &[3, low, high, 8, 128, 128, 128, 128, 0, 0]);
            assert_eq!(got.buttons, button, "{bit}");
            assert_eq!(
                (got.left_trigger, got.right_trigger),
                match bit {
                    8 => (1., 0.),
                    9 => (0., 1.),
                    _ => (0., 0.),
                }
            );
        }
        let got = read(&mut p, &[3, 0, 0, 3, 255, 0, 0, 255, 255, 51]);
        assert_eq!(got.buttons, RIGHT | DOWN);
        assert_eq!((got.left, got.right), ([1., 1.], [-1., -1.]));
        assert_eq!(
            (got.left_trigger, (got.right_trigger * 255.).round()),
            (1., 51.)
        );
        // Another report, or one cut short, is not the gamepad's.
        assert!(feed(&mut p, ms(0), &[4, 1, 2, 3]).pad.is_none());
        assert!(feed(&mut p, ms(0), &[]).pad.is_none());
        survives_anything(|| Box::new(pad()));
    }

    #[test]
    fn known_makes_have_their_own_numbering() {
        // PowerA for the Switch: 1 is Y (left), 2 is B (bottom), 3 is A (right), 4 is X (top).
        let mut p = Hid::new(0x20d6, 0xa711, "Core", Descriptor::parse(PAD));
        let mut place = |bits| read(&mut p, &[3, bits, 0, 8, 128, 128, 128, 128, 0, 0]).buttons;
        assert_eq!(
            [1, 2, 4, 8].map(&mut place),
            [button::X, button::A, button::B, button::Y]
        );
        assert_eq!(p.kind(), Kind::SwitchPro);
    }

    #[test]
    fn steam_links_xbox_controller_has_its_triggers_on_z() {
        let mut d = PAD[..PAD.len() - 11].to_vec();
        let at = d
            .windows(4)
            .position(|w| w == [0x09, 0x30, 0x09, 0x31])
            .unwrap();
        d.splice(
            at + 4..at + 8,
            [0x09, 0x32, 0x09, 0x33, 0x09, 0x34, 0x09, 0x35],
        );
        let count = d.len() - 3;
        assert_eq!(d[count - 1], 0x95);
        d[count] = 6;
        d.push(0xc0);
        let mut p = Hid::new(0x045e, 0x028e, "GamePad-1", Descriptor::parse(&d));
        assert!(p.xbox);
        let got = read(&mut p, &[3, 0, 0b100_1000, 8, 128, 128, 255, 0, 0, 0]);
        assert_eq!(got.buttons, button::UP | button::RIGHT);
        assert_eq!(
            (got.left_trigger, got.right_trigger, got.right),
            (1., 0., [-1., 1.])
        );
    }

    #[test]
    fn sixteen_bit_axes_with_a_wrong_maximum_and_nintendos_own_protocol() {
        let d = [
            0x05, 0x01, 0x09, 0x04, 0xa1, 0x01, 0x85, 0x3f, 0x05, 0x09, 0x19, 1, 0x29, 16, 0x15, 0,
            0x25, 1, 0x75, 1, 0x95, 16, 0x81, 2, 0x05, 1, 0x09, 0x39, 0x25, 7, 0x75, 8, 0x95, 1,
            0x81, 0x42, 0x09, 0x30, 0x09, 0x31, 0x09, 0x33, 0x09, 0x34, 0x16, 0, 0, 0x26, 0xff,
            0xff, 0x75, 16, 0x95, 4, 0x81, 2, 0x06, 0, 0xff, 0x85, 0x21, 0x09, 1, 0x75, 8, 0x95,
            48, 0x81, 2, 0x85, 0x30, 0x09, 2, 0x81, 2,
        ];
        let mut all = d.to_vec();
        all.push(0xc0);
        assert!(!Descriptor::parse(&all).speaks_nintendo());
        let mut p = Hid::new(0x1234, 1, "Copy", Descriptor::parse(&all));
        assert_eq!(p.kind(), Kind::SwitchPro);
        let r = |x: u16| {
            let mut r = vec![0x3f, 2, 0, 8];
            for v in [x, 0x8000, 0x8000, 0x8000] {
                r.extend(v.to_le_bytes());
            }
            r
        };
        let got = read(&mut p, &r(0x9000)); // where it rests
        assert_eq!((got.buttons, got.left[0]), (button::B, 0.));
        assert!(read(&mut p, &r(0xffff)).left[0] > 0.99);
        all.truncate(d.len());
        all.extend([0x85, 0x01, 0x09, 3, 0x91, 2, 0xc0]);
        assert!(Descriptor::parse(&all).speaks_nintendo());
    }

    #[test]
    fn no_descriptor_is_too_strange() {
        for cut in 0..PAD.len() {
            Descriptor::parse(&PAD[..cut]);
            let mut odd = PAD.to_vec();
            odd[cut] = 0xff;
            let mut p = Hid::new(0, 0, "", Descriptor::parse(&odd));
            for len in 0..12 {
                feed(&mut p, ms(0), &[3; 12][..len]);
            }
        }
        // A mouse is no gamepad, and its buttons are not read.
        let mouse = [
            0x05, 1, 0x09, 2, 0xa1, 1, 0x05, 9, 0x19, 1, 0x29, 3, 0x75, 1, 0x95, 3, 0x81, 2, 0xc0,
        ];
        let d = Descriptor::parse(&mouse);
        assert!(!d.is_gamepad() && d.fields.is_empty() && d.collections == [(1, 2)]);
        // Buttons as a list of the ones that are held.
        let list = [
            0x05, 1, 0x09, 5, 0xa1, 1, 0x05, 9, 0x19, 1, 0x29, 16, 0x15, 1, 0x25, 16, 0x75, 8,
            0x95, 2, 0x81, 0, 0xc0,
        ];
        let mut p = Hid::new(0, 0, "", Descriptor::parse(&list));
        assert_eq!(read(&mut p, &[1, 12]).buttons, button::A | button::START);
        assert_eq!(read(&mut p, &[0, 0]).buttons, 0);
    }

    #[test]
    fn hats() {
        assert_eq!([0, 2, 7, 8, -1].map(hat), [1, 8, 5, 0, 0]);
    }
}
