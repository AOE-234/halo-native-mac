//! Wired Xbox One controllers of other makers (GIP, the Gaming Input Protocol). macOS's own driver takes Microsoft's
//! controllers only. A GIP controller stays dark and silent until the host powers it on, and many want a few packets more.
use super::*;
use crate::button;

/// Class, subclass and protocol of the interface.
pub const INTERFACE: [u8; 3] = [0xff, 0x47, 0xd0];
const ACK: u8 = 0x01;
const ANNOUNCE: u8 = 0x02;
const IDENTIFY: u8 = 0x04;
const POWER: u8 = 0x05;
const AUTHENTICATE: u8 = 0x06;
const HOME: u8 = 0x07;
const RUMBLE: u8 = 0x09;
const LIGHT: u8 = 0x0a;
const INPUT: u8 = 0x20;
/// Options: the packet wants an answer; it belongs to the protocol itself.
const WANTS_ACK: u8 = 0x10;
const INTERNAL: u8 = 0x20;

const FINISH: &[u8] = &[
    ACK, INTERNAL, 0, 9, 0, IDENTIFY, INTERNAL, 0x3a, 0, 0, 0, 0x80, 0,
];
const START_INPUT: &[u8] = &[POWER, INTERNAL, 0, 0x0f, 0x06];
const BUZZ: &[u8] = &[RUMBLE, 0, 0, 9, 0, 0x0f, 0, 0, 0x1d, 0x1d, 0xff, 0, 0];
const STILL: &[u8] = &[RUMBLE, 0, 0, 9, 0, 0x0f, 0, 0, 0, 0, 0, 0, 0];
/// What each controller is sent first, in this order (Linux's xpad). 0 stands for every maker and model. The third byte
/// is the packet's number.
const START: [(u16, u16, &[u8]); 14] = [
    (0x0e6f, 0x0165, FINISH),
    (0x0f0d, 0x0067, FINISH),
    (0, 0, &[POWER, INTERNAL, 0, 1, 0]),
    (0x045e, 0x02ea, START_INPUT),
    (0x045e, 0x0b00, START_INPUT),
    (0x045e, 0x0b00, &[0x4d, WANTS_ACK, 0, 2, 0x07, 0]),
    (0, 0, &[LIGHT, INTERNAL, 0, 3, 0, 1, 0x14]),
    (0, 0, &[AUTHENTICATE, INTERNAL, 0, 2, 1, 0]),
    // These send nothing before they have rumbled.
    (0x24c6, 0x541a, BUZZ),
    (0x24c6, 0x542a, BUZZ),
    (0x24c6, 0x543a, BUZZ),
    (0x24c6, 0x541a, STILL),
    (0x24c6, 0x542a, STILL),
    (0x24c6, 0x543a, STILL),
];

pub struct Gip {
    vendor: u16,
    product: u16,
    number: u8,
    pad: RawPad,
    heard: bool,
    started: Option<Duration>,
    buzz: Buzz,
}

pub fn decode(r: &[u8]) -> Option<RawPad> {
    if r.len() < 18 || r[0] != INPUT || r[3] < 14 || r.len() < 4 + usize::from(r[3]) {
        return None;
    }
    const MAP: [(u32, u16); 14] = [
        (1 << 2, button::START),
        (1 << 3, button::BACK),
        (1 << 4, button::A),
        (1 << 5, button::B),
        (1 << 6, button::X),
        (1 << 7, button::Y),
        (1 << 8, button::UP),
        (1 << 9, button::DOWN),
        (1 << 10, button::LEFT),
        (1 << 11, button::RIGHT),
        (1 << 12, button::LEFT_SHOULDER),
        (1 << 13, button::RIGHT_SHOULDER),
        (1 << 14, button::LEFT_THUMB),
        (1 << 15, button::RIGHT_THUMB),
    ];
    let pull = |at| f32::from(u16_at(r, at) & 0x3ff) / 1023.;
    let sticks = [10, 12, 14, 16].map(|at| axis(i16_at(r, at)));
    Some(RawPad {
        buttons: mapped(u32::from(u16_at(r, 4)), &MAP),
        left: [sticks[0], sticks[1]],
        right: [sticks[2], sticks[3]],
        left_trigger: pull(6),
        right_trigger: pull(8),
    })
}

impl Gip {
    pub fn new(vendor: u16, product: u16) -> Self {
        Self {
            vendor,
            product,
            number: 0,
            pad: RawPad::default(),
            heard: false,
            started: None,
            buzz: Buzz::default(),
        }
    }
    fn numbered(&mut self, packet: &[u8]) -> Vec<u8> {
        let mut packet = packet.to_vec();
        packet[2] = self.number;
        self.number = self.number.wrapping_add(1);
        packet
    }
    fn wake(&mut self, now: Duration, out: &mut Out) {
        self.started = Some(now);
        for (vendor, product, packet) in START {
            if (vendor == 0 || vendor == self.vendor) && (product == 0 || product == self.product) {
                let packet = self.numbered(packet);
                out.send.push(Send::Report(packet));
            }
        }
    }
    /// The two triggers' own motors stay still: the game knows of two motors only.
    fn motors(&mut self, motors: Motors) -> Vec<u8> {
        let (left, right) = (scaled(motors.low, 100), scaled(motors.high, 100));
        self.numbered(&[RUMBLE, 0, 0, 9, 0, 0x0f, 0, 0, left, right, 0xff, 0, 0xeb])
    }
}
impl Driver for Gip {
    fn start(&mut self, now: Duration, out: &mut Out) {
        self.wake(now, out);
    }
    fn report(&mut self, now: Duration, r: &[u8], out: &mut Out) {
        if r.len() < 4 {
            return;
        }
        match r[0] {
            // It says hello when it is plugged in, and again when it has started anew. Once for each is enough.
            ANNOUNCE
                if self
                    .started
                    .is_none_or(|at| now.saturating_sub(at) > Duration::from_millis(500)) =>
            {
                self.wake(now, out);
            }
            HOME if r.len() >= 5 => {
                if r[1] == WANTS_ACK | INTERNAL {
                    let answer = [ACK, INTERNAL, r[2], 9, 0, HOME, INTERNAL, 2, 0, 0, 0, 0, 0];
                    out.send.push(Send::Report(answer.to_vec()));
                }
                self.pad.buttons &= !button::GUIDE;
                if r[4] & 3 != 0 {
                    self.pad.buttons |= button::GUIDE;
                }
                out.pad = self.heard.then_some(self.pad);
            }
            _ => {
                if let Some(pad) = decode(r) {
                    let home = self.pad.buttons & button::GUIDE;
                    self.pad = pad;
                    self.pad.buttons |= home;
                    self.heard = true;
                    out.pad = Some(self.pad);
                }
            }
        }
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        if let Some(motors) = self.buzz.due(now, Duration::from_secs(1)) {
            let packet = self.motors(motors);
            out.send.push(Send::Newest(packet));
        }
    }
    fn busy(&self) -> bool {
        self.buzz.busy()
    }
    fn seat(&mut self, _: Option<usize>, _: &mut Out) {
        self.buzz.quiet();
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        let packet = self.motors(Motors::default());
        out.send.push(Send::Report(packet));
    }
    fn kind(&self) -> Kind {
        Kind::Xbox
    }
    fn heard(&self) -> bool {
        self.heard
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    fn started(vendor: u16, product: u16) -> (Gip, Vec<Vec<u8>>) {
        let (mut pad, mut out) = (Gip::new(vendor, product), Out::default());
        pad.start(ms(0), &mut out);
        let packets = out.send.into_iter().map(|s| match s {
            Send::Report(p) => p,
            other => panic!("{other:?}"),
        });
        (pad, packets.collect())
    }

    #[test]
    fn it_is_powered_on_with_what_its_make_needs() {
        let (_, pdp) = started(0x0e6f, 0x02a8);
        assert_eq!(
            pdp,
            [
                &[5, 0x20, 0, 1, 0][..],
                &[0x0a, 0x20, 1, 3, 0, 1, 0x14],
                &[6, 0x20, 2, 2, 1, 0]
            ]
        );
        let (_, power_a) = started(0x24c6, 0x543a);
        assert_eq!(power_a.len(), 5);
        assert_eq!((power_a[3][8], power_a[4][8], power_a[4][2]), (0x1d, 0, 4));
        assert_eq!(started(0x0f0d, 0x0067).1[0][0], ACK);
    }

    #[test]
    fn a_report_is_read() {
        let mut r = [0; 18];
        (r[0], r[3]) = (INPUT, 14);
        for (bit, expect) in [
            (0, 0),
            (2, button::START),
            (3, button::BACK),
            (4, button::A),
            (5, button::B),
            (6, button::X),
            (7, button::Y),
            (8, button::UP),
            (9, button::DOWN),
            (10, button::LEFT),
            (11, button::RIGHT),
            (12, button::LEFT_SHOULDER),
            (13, button::RIGHT_SHOULDER),
            (14, button::LEFT_THUMB),
            (15, button::RIGHT_THUMB),
        ] {
            let mut r = r;
            r[4..6].copy_from_slice(&(1_u16 << bit).to_le_bytes());
            assert_eq!(decode(&r).unwrap().buttons, expect);
        }
        r[6..8].copy_from_slice(&1023_u16.to_le_bytes());
        r[12..14].copy_from_slice(&i16::MAX.to_le_bytes());
        r[14..16].copy_from_slice(&i16::MIN.to_le_bytes());
        let pad = decode(&r).unwrap();
        assert_eq!((pad.left_trigger, pad.right_trigger), (1., 0.));
        assert_eq!((pad.left, pad.right), ([0., 1.], [-1., 0.]));
        assert_eq!(decode(&r[..17]), None);
        r[3] = 30; // says it is longer than it is
        assert_eq!(decode(&r), None);
        survives_anything(&[INPUT], Gip::new(0x24c6, 0x541a));
    }

    #[test]
    fn home_is_answered_and_kept_and_a_new_start_is_noticed() {
        let (mut pad, _) = started(0x0e6f, 0x02a8);
        let mut input = [0; 18];
        (input[0], input[3], input[4]) = (INPUT, 14, 1 << 4);
        feed(&mut pad, ms(1), &input);
        let out = feed(&mut pad, ms(2), &[HOME, 0x30, 9, 2, 1, 0x5b]);
        assert_eq!(out.pad.unwrap().buttons, button::GUIDE | button::A);
        assert_eq!(
            out.send,
            [Send::Report(vec![
                1, 0x20, 9, 9, 0, 7, 0x20, 2, 0, 0, 0, 0, 0
            ])]
        );
        assert_eq!(
            feed(&mut pad, ms(3), &input).pad.unwrap().buttons,
            button::GUIDE | button::A
        );
        assert_eq!(
            feed(&mut pad, ms(4), &[HOME, 0x20, 10, 2, 0, 0x5b])
                .pad
                .unwrap()
                .buttons,
            button::A
        );
        assert!(
            feed(&mut pad, ms(5), &[ANNOUNCE, 0x20, 1, 0])
                .send
                .is_empty()
        );
        assert_eq!(
            feed(&mut pad, ms(900), &[ANNOUNCE, 0x20, 1, 0]).send.len(),
            3
        );
    }

    #[test]
    fn rumble() {
        let mut pad = Gip::new(0, 0);
        pad.rumble(Motors {
            low: 65535,
            high: 32768,
        });
        assert_eq!(
            ticked(&mut pad, ms(0)),
            [Send::Newest(vec![
                9, 0, 0, 9, 0, 0x0f, 0, 0, 100, 51, 0xff, 0, 0xeb
            ])]
        );
    }
}
