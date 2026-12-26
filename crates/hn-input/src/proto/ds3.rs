//! Sony's DualShock 3 and Sixaxis (054c:0268) by cable. macOS lists it and has no driver for it. It sends nothing, its
//! four lights blinking, until the host has asked for two feature reports, as a PlayStation 3 does.
use super::*;
use crate::button;

pub const VENDOR: u16 = 0x054c;
pub const PRODUCT: u16 = 0x0268;
const REPORT: u8 = 1;
const OUTPUT: usize = 49;
/// Felt from here on: the small motor only turns on or off.
const FELT: u16 = 6554;

#[derive(Default)]
pub struct Ds3 {
    heard: bool,
    asked: Duration,
    /// Copies of the controller may report the triggers as buttons only.
    analog: bool,
    player: Option<usize>,
    motors: Motors,
    buzz: Buzz,
}

pub fn output(player: Option<usize>, motors: Motors) -> Vec<u8> {
    let mut out = vec![0; OUTPUT];
    let strong = scaled(motors.low, 255);
    let weak = motors.high >= FELT;
    out[0] = REPORT;
    // Each motor: for how long, how strong. The small one is on the right.
    (out[2], out[3]) = (if weak { 0xff } else { 0 }, u8::from(weak));
    (out[4], out[5]) = (if strong > 0 { 0xff } else { 0 }, strong);
    out[10] = player.map_or(0, |p| 2 << (p % 4));
    for light in out[11..31].as_chunks_mut::<5>().0 {
        *light = [0xff, 0x27, 0x10, 0x00, 0x32]; // steady while it is on
    }
    out
}

pub fn decode(r: &[u8], analog: bool) -> RawPad {
    const MAP: [(u32, u16); 15] = [
        (1 << 0, button::BACK),
        (1 << 1, button::LEFT_THUMB),
        (1 << 2, button::RIGHT_THUMB),
        (1 << 3, button::START),
        (1 << 4, button::UP),
        (1 << 5, button::RIGHT),
        (1 << 6, button::DOWN),
        (1 << 7, button::LEFT),
        (1 << 10, button::LEFT_SHOULDER),
        (1 << 11, button::RIGHT_SHOULDER),
        (1 << 12, button::Y), // triangle
        (1 << 13, button::B), // circle
        (1 << 14, button::A), // cross
        (1 << 15, button::X), // square
        (1 << 16, button::GUIDE),
    ];
    let bits = u32::from(r[2]) | u32::from(r[3]) << 8 | u32::from(r[4] & 1) << 16;
    let axis = |v: u8| (f32::from(v) - 128.) / if v >= 128 { 127. } else { 128. };
    let pull = |v: u8, down: u32| {
        if analog {
            f32::from(v) / 255.
        } else {
            f32::from(u8::from(bits & down != 0))
        }
    };
    RawPad {
        buttons: mapped(bits, &MAP),
        left: [axis(r[6]), -axis(r[7])],
        right: [axis(r[8]), -axis(r[9])],
        left_trigger: pull(r[18], 1 << 8),
        right_trigger: pull(r[19], 1 << 9),
    }
}

impl Ds3 {
    fn wake(&mut self, now: Duration, out: &mut Out) {
        self.asked = now;
        out.send.push(Send::Get { id: 0xf2, len: 17 });
        out.send.push(Send::Get { id: 0xf5, len: 8 });
    }
}
impl Driver for Ds3 {
    fn start(&mut self, now: Duration, out: &mut Out) {
        self.wake(now, out);
    }
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        if r.len() < 20 || r[0] != REPORT {
            return;
        }
        // Before it is awake it may send zeros, which would be both sticks in a corner.
        if !self.heard && [2, 3, 4, 6, 7, 8, 9, 18, 19].iter().all(|&i| r[i] == 0) {
            return;
        }
        self.heard = true;
        self.analog |= r[18] != 0 || r[19] != 0;
        out.pad = Some(decode(r, self.analog));
        if let (true, Some(&charge)) = (r.len() > 30, r.get(30)) {
            out.battery = match charge {
                0xee | 0xef => Some(Battery {
                    level: 1.,
                    charging: charge == 0xee,
                }),
                0..=5 => Some(Battery {
                    level: f32::from(charge) / 5.,
                    charging: false,
                }),
                _ => None,
            };
        }
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        if !self.heard && now.saturating_sub(self.asked) >= Duration::from_secs(1) {
            self.wake(now, out);
        }
        // It stops by itself after five seconds.
        if let Some(motors) = self.buzz.due(now, Duration::from_secs(1)) {
            self.motors = motors;
            out.send.push(Send::Newest(output(self.player, motors)));
        }
    }
    fn busy(&self) -> bool {
        self.buzz.busy()
    }
    fn seat(&mut self, player: Option<usize>, out: &mut Out) {
        self.player = player;
        out.send.push(Send::Report(output(player, self.motors)));
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        out.send.push(Send::Report(output(None, Motors::default())));
    }
    fn kind(&self) -> Kind {
        Kind::DualShock3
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

    fn report() -> [u8; 49] {
        let mut r = [0; 49];
        r[0] = 1;
        r[6..10].fill(128);
        r
    }

    #[test]
    fn it_is_woken_until_it_answers() {
        let mut pad = Ds3::default();
        let mut out = Out::default();
        pad.start(ms(0), &mut out);
        let wake = [
            Send::Get { id: 0xf2, len: 17 },
            Send::Get { id: 0xf5, len: 8 },
        ];
        assert_eq!(out.send, wake);
        assert!(ticked(&mut pad, ms(500)).is_empty());
        assert_eq!(ticked(&mut pad, ms(1000)), wake);
        let mut asleep = [0; 49];
        asleep[0] = 1;
        assert_eq!(feed(&mut pad, ms(1001), &asleep).pad, None);
        assert_eq!(
            feed(&mut pad, ms(1002), &report()).pad,
            Some(RawPad::default())
        );
        assert!(ticked(&mut pad, ms(9000)).is_empty());
    }

    #[test]
    fn every_button_stick_and_trigger() {
        let with = |change: &dyn Fn(&mut [u8; 49])| {
            let mut r = report();
            change(&mut r);
            feed(&mut Ds3::default(), ms(0), &r).pad.unwrap()
        };
        use button::*;
        let first = [BACK, LEFT_THUMB, RIGHT_THUMB, START, UP, RIGHT, DOWN, LEFT];
        let second = [0, 0, LEFT_SHOULDER, RIGHT_SHOULDER, Y, B, A, X];
        for bit in 0..8 {
            assert_eq!(with(&|r| r[2] = 1 << bit).buttons, first[bit]);
            assert_eq!(with(&|r| r[3] = 1 << bit).buttons, second[bit]);
        }
        assert_eq!(with(&|r| r[4] = 1).buttons, GUIDE);
        assert_eq!(with(&|r| (r[6], r[7]) = (255, 0)).left, [1., 1.]);
        assert_eq!(with(&|r| (r[8], r[9]) = (0, 255)).right, [-1., -1.]);
        assert_eq!(with(&|r| r[18] = 255).left_trigger, 1.);
        assert_eq!(with(&|r| r[19] = 51).right_trigger, 0.2);
        // A copy that has no pressure.
        assert_eq!(with(&|r| r[3] = 3).right_trigger, 1.);
    }

    #[test]
    fn lights_and_motors() {
        assert_eq!(
            [0, 1, 2, 3].map(|p| output(Some(p), Motors::default())[10]),
            [2, 4, 8, 16]
        );
        let mut pad = Ds3::default();
        pad.seat(Some(1), &mut Out::default());
        pad.rumble(Motors {
            low: 65535,
            high: 30000,
        });
        assert!(pad.busy());
        let sent = ticked(&mut pad, ms(0));
        let [Send::Newest(r)] = &sent[..] else {
            panic!("{sent:?}")
        };
        assert_eq!(
            (r.len(), &r[..6], r[10]),
            (49, &[1, 0, 0xff, 1, 0xff, 255][..], 4)
        );
        assert_eq!(
            output(None, Motors { low: 1, high: 100 })[2..6],
            [0, 0, 0xff, 1]
        );
        survives_anything(|| Box::new(Ds3::default()));
    }
}
