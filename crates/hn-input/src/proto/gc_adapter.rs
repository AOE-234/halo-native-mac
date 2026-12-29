//! Nintendo's USB adapter for four GameCube controllers (057e:0337, WUP-028). One HID device that is no gamepad itself: each
//! of its reports has all four sockets in it. After SDL's `SDL_hidapi_gamecube.c`. Nobody here has tried it with a real one.
use super::{nintendo::*, *};

pub const MODEL: (u16, u16) = (0x057e, 0x0337);
/// It sends nothing before it was told this.
pub const BEGIN: u8 = 0x13;
/// The motors of all four sockets, a byte for each.
const SHAKE: u8 = 0x11;
const REPORT: u8 = 0x21;
pub const PORTS: usize = 4;
/// What one socket says.
const SHARE: usize = 9;
const CABLE: u8 = 0x10;
const WIRELESS: u8 = 0x20;
/// The adapter's second plug is in as well, which the motors need.
const POWER: u8 = 0x04;

/// What each socket says, and nothing where it is empty. `None`: not a report about controllers.
pub fn ports(report: &[u8]) -> Option<[Option<&[u8]>; PORTS]> {
    let (&REPORT, all) = report.split_first()? else {
        return None;
    };
    let mut shares = all.as_chunks::<SHARE>().0.iter();
    let mut found = [None; PORTS];
    for port in &mut found {
        let share = shares.next()?;
        *port = (share[0] & (CABLE | WIRELESS) != 0).then_some(&share[..]);
    }
    Some(found)
}
/// One without a cable says that it is there even when nobody has switched it on.
pub fn is_wireless(share: &[u8]) -> bool {
    share[0] & WIRELESS != 0
}
/// What the motors of all four do from now on.
pub fn shake(on: [bool; PORTS]) -> Vec<u8> {
    let mut packet = vec![SHAKE];
    packet.extend(on.map(u8::from));
    packet
}

/// The controller in one socket. What it wants to send is one byte: whether it shakes.
#[derive(Default)]
pub struct Port {
    middle: Option<[u8; 4]>,
    power: bool,
    buzz: Buzz,
}

/// The sticks do not reach the ends of a byte.
const REACH: f32 = 88.;
/// Where the triggers begin to be pulled, and where they are down.
const PULL: [f32; 2] = [45., 190.];
/// The motor turns or it does not.
const FELT: u16 = 6554;

fn decode(r: &[u8], middle: [u8; 4]) -> RawPad {
    // As the Switch 2's GameCube controller names them, so that the menu's signs are right for both.
    const MAP: [(u16, u32); 10] = [
        (0x01, A),
        (0x02, B),
        (0x04, X),
        (0x08, Y),
        (0x10, LEFT),
        (0x20, RIGHT),
        (0x40, DOWN),
        (0x80, UP),
        (0x100, PLUS),
        (0x200, R),
    ];
    let down = u16::from_le_bytes([r[1], r[2]]);
    let bits = MAP.iter().filter(|(bit, _)| down & bit != 0);
    let bits = bits.fold(0, |all, (_, name)| all | name);
    let axis = |i: usize| ((f32::from(r[3 + i]) - f32::from(middle[i])) / REACH).clamp(-1., 1.);
    let pull = |i: usize, click: u16| {
        let part = (f32::from(r[i]) - PULL[0]) / (PULL[1] - PULL[0]);
        if down & click != 0 {
            1.
        } else {
            part.clamp(0., 1.)
        }
    };
    RawPad {
        left_trigger: pull(7, 0x800),
        right_trigger: pull(8, 0x400),
        ..whole(bits, [axis(0), axis(1)], [axis(2), axis(3)])
    }
}

impl Driver for Port {
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        if r.len() < SHARE {
            return;
        }
        self.power = r[0] & POWER != 0 && !is_wireless(r);
        // Its sticks are at rest when it is plugged in. One that somebody pushes just then has the usual middle.
        let middle = *self.middle.get_or_insert_with(|| {
            let near = |v: u8| if v.abs_diff(128) < 30 { v } else { 128 };
            [r[3], r[4], r[5], r[6]].map(near)
        });
        out.pad = Some(decode(r, middle));
    }
    fn tick(&mut self, now: Duration, out: &mut Out) {
        if let Some(motors) = self.buzz.due(now, Duration::from_secs(1)) {
            let on = self.power && motors.low.max(motors.high) >= FELT;
            out.send.push(Send::Newest(vec![u8::from(on)]));
        }
    }
    fn busy(&self) -> bool {
        self.buzz.busy()
    }
    fn rumble(&mut self, motors: Motors) {
        self.buzz.set(motors);
    }
    fn stop(&mut self, out: &mut Out) {
        out.send.push(Send::Newest(vec![0]));
    }
    fn kind(&self) -> Kind {
        Kind::GameCube
    }
    fn heard(&self) -> bool {
        self.middle.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button;

    const REST: [u8; 9] = [0x14, 0, 0, 130, 126, 128, 129, 30, 33];
    fn report(shares: [[u8; 9]; 4]) -> Vec<u8> {
        let mut all = vec![REPORT];
        all.extend(shares.concat());
        all
    }
    fn pad(port: &mut Port, share: [u8; 9]) -> RawPad {
        let mut out = Out::default();
        port.report(Duration::ZERO, &share, &mut out);
        out.pad.unwrap()
    }

    #[test]
    fn four_sockets_in_one_report() {
        let mut wavebird = REST;
        wavebird[0] = 0x20;
        let all = report([REST, [0; 9], wavebird, [4; 9]]);
        let found = ports(&all).unwrap();
        assert_eq!(found.map(|p| p.is_some()), [true, false, true, false]);
        assert!(!is_wireless(found[0].unwrap()) && is_wireless(found[2].unwrap()));
        for wrong in [&[][..], &[REPORT], &all[..36], &[0x20; 37]] {
            assert!(ports(wrong).is_none());
        }
    }

    #[test]
    fn buttons_sticks_and_triggers() {
        let mut port = Port::default();
        assert_eq!(pad(&mut port, REST), RawPad::default());
        let mut r = REST;
        // Nintendo's A is on the right, as on the controllers the menu names the same way.
        for (byte, bit, name) in [
            (1, 0x01, button::B),
            (1, 0x02, button::A),
            (1, 0x04, button::Y),
            (1, 0x08, button::X),
            (1, 0x10, button::LEFT),
            (1, 0x20, button::RIGHT),
            (1, 0x40, button::DOWN),
            (1, 0x80, button::UP),
            (2, 0x01, button::START),
            (2, 0x02, button::RIGHT_SHOULDER),
        ] {
            (r[1], r[2]) = (0, 0);
            r[byte] = bit;
            assert_eq!(pad(&mut port, r).buttons, name, "{byte} {bit:#x}");
        }
        // The click at the end of a trigger is a full pull.
        (r[1], r[2]) = (0, 0x08);
        let p = pad(&mut port, r);
        assert_eq!((p.left_trigger, p.right_trigger), (1., 0.));
        r = REST;
        (r[3], r[4], r[8]) = (255, 40, 120);
        let p = pad(&mut port, r);
        assert_eq!(p.left[0], 1.);
        assert!(p.left[1] < -0.9 && p.right_trigger > 0.4 && p.right_trigger < 0.6);
    }

    #[test]
    fn it_shakes_only_with_the_second_plug() {
        let strong = Motors {
            low: u16::MAX,
            high: 0,
        };
        for (status, on) in [(0x14, 1), (0x10, 0), (0x24, 0)] {
            let mut port = Port::default();
            let mut share = REST;
            share[0] = status;
            pad(&mut port, share);
            port.rumble(strong);
            let mut out = Out::default();
            port.tick(Duration::from_secs(1), &mut out);
            assert_eq!(out.send, [Send::Newest(vec![on])], "{status:#x}");
        }
        assert_eq!(shake([true, false, false, true]), [0x11, 1, 0, 0, 1]);
    }
}
