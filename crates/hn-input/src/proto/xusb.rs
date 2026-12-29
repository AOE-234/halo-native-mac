//! Wired Xbox 360 controllers (XUSB). macOS has no driver for them, so they are read from the USB interface itself.
use super::*;
use crate::button;

/// Class, subclass and protocol of the interface: the control part of a wired controller. A wireless receiver's ends in
/// 0x81, a headset's in 0x02.
pub const INTERFACE: [u8; 3] = [0xff, 0x5d, 0x01];
const LENGTH: usize = 20;

#[derive(Default)]
pub struct Xusb {
    heard: bool,
    buzz: Buzz,
}

/// The strong motor on the left, the weak one on the right. It goes on until the next packet.
pub fn rumble(motors: Motors) -> Vec<u8> {
    let (left, right) = (scaled(motors.low, 255), scaled(motors.high, 255));
    vec![0x00, 0x08, 0x00, left, right, 0x00, 0x00, 0x00]
}
/// The ring of light: a player's quarter, or all four blinking slowly.
pub fn ring(player: Option<usize>) -> Vec<u8> {
    vec![0x01, 0x03, player.map_or(0x0e, |p| 6 + (p % 4) as u8)]
}

pub fn decode(r: &[u8]) -> Option<RawPad> {
    if r.len() < LENGTH || r[0] != 0 || usize::from(r[1]) != LENGTH {
        return None;
    }
    // XInput's own numbering is this report's: only the Home button is not in it.
    let sticks = [6, 8, 10, 12].map(|at| axis(i16_at(r, at)));
    Some(RawPad {
        buttons: u16_at(r, 2) & (button::ALL | button::GUIDE),
        left: [sticks[0], sticks[1]],
        right: [sticks[2], sticks[3]],
        left_trigger: f32::from(r[4]) / 255.,
        right_trigger: f32::from(r[5]) / 255.,
    })
}

impl Driver for Xusb {
    fn start(&mut self, _: Duration, out: &mut Out) {
        out.send.push(Send::Report(ring(None)));
    }
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        out.pad = decode(r);
        self.heard |= out.pad.is_some();
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        if let Some(motors) = self.buzz.due(now, Duration::from_secs(1)) {
            out.send.push(Send::Newest(rumble(motors)));
        }
    }
    fn busy(&self) -> bool {
        self.buzz.busy()
    }
    fn seat(&mut self, player: Option<usize>, out: &mut Out) {
        out.send.push(Send::Report(ring(player)));
        self.buzz.quiet();
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        out.send.push(Send::Report(rumble(Motors::default())));
    }
    fn kind(&self) -> Kind {
        Kind::Xbox360
    }
    fn heard(&self) -> bool {
        self.heard
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    #[test]
    fn a_report_is_read_and_others_are_not() {
        let mut r = [0; 20];
        r[1] = 20;
        assert_eq!(decode(&r), Some(RawPad::default()));
        for (byte, bit, expect) in [
            (2, 0, button::UP),
            (2, 1, button::DOWN),
            (2, 2, button::LEFT),
            (2, 3, button::RIGHT),
            (2, 4, button::START),
            (2, 5, button::BACK),
            (2, 6, button::LEFT_THUMB),
            (2, 7, button::RIGHT_THUMB),
            (3, 0, button::LEFT_SHOULDER),
            (3, 1, button::RIGHT_SHOULDER),
            (3, 2, button::GUIDE),
            (3, 3, 0),
            (3, 4, button::A),
            (3, 5, button::B),
            (3, 6, button::X),
            (3, 7, button::Y),
        ] {
            let mut r = r;
            r[byte] = 1 << bit;
            assert_eq!(decode(&r).unwrap().buttons, expect);
        }
        (r[4], r[5]) = (255, 51);
        r[6..14].copy_from_slice(&[0xff, 0x7f, 0x00, 0x80, 0, 0, 0xff, 0x7f]);
        let pad = decode(&r).unwrap();
        assert_eq!((pad.left_trigger, pad.right_trigger), (1., 0.2));
        assert_eq!((pad.left, pad.right), ([1., -1.], [0., 1.]));
        // What it says when it connects.
        assert_eq!(decode(&[1, 3, 14]), None);
        assert_eq!(decode(&r[..19]), None);
        survives_anything(&[0, LENGTH as u8], Xusb::default());
    }

    #[test]
    fn ring_and_rumble() {
        assert_eq!(ring(None), [1, 3, 14]);
        assert_eq!([0, 1, 2, 3].map(|p| ring(Some(p))[2]), [6, 7, 8, 9]);
        let mut pad = Xusb::default();
        pad.rumble(Motors {
            low: 65535,
            high: 0x8000,
        });
        assert_eq!(
            ticked(&mut pad, ms(0)),
            [Send::Newest(vec![0, 8, 0, 255, 128, 0, 0, 0])]
        );
        let mut out = Out::default();
        pad.stop(&mut out);
        assert_eq!(out.send, [Send::Report(vec![0, 8, 0, 0, 0, 0, 0, 0])]);
    }
}
