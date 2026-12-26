//! From what a controller reports to the numbers XInput uses.
use hn_abi::services::PadState;

/// `XINPUT_GAMEPAD_*`.
pub mod button {
    pub const UP: u16 = 0x0001;
    pub const DOWN: u16 = 0x0002;
    pub const LEFT: u16 = 0x0004;
    pub const RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LEFT_THUMB: u16 = 0x0040;
    pub const RIGHT_THUMB: u16 = 0x0080;
    pub const LEFT_SHOULDER: u16 = 0x0100;
    pub const RIGHT_SHOULDER: u16 = 0x0200;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
    /// The Home button: Xbox, PS, Guide, Steam. Windows has the same bit, and XInput never reports it.
    pub const GUIDE: u16 = 0x0400;
    /// Every button XInput reports. The Home button is not one of them.
    pub const ALL: u16 = 0xf3ff;
}

/// A controller as it reports itself. Sticks are x and y from -1 to 1 with up positive, triggers 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawPad {
    /// [`button`] bits.
    pub buttons: u16,
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub left_trigger: f32,
    pub right_trigger: f32,
}

/// How far a stick or trigger must move before it counts. The engines have dead zones of their own, so nothing is cut
/// off unless the player asks for it, as in Halo Couch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Part of each stick's travel that counts as rest, 0 to 0.9.
    pub left_dead: f32,
    pub right_dead: f32,
    /// Trigger travel that counts as rest, and the travel that counts as fully pulled.
    pub trigger_rest: f32,
    pub trigger_full: f32,
}
impl Default for Tuning {
    fn default() -> Self {
        Self {
            left_dead: 0.,
            right_dead: 0.,
            trigger_rest: 0.,
            trigger_full: 1.,
        }
    }
}

impl Tuning {
    /// For a controller whose sticks come to rest anywhere within `rest` of the middle.
    pub(crate) fn resting(rest: [f32; 2]) -> Self {
        Self {
            left_dead: rest[0],
            right_dead: rest[1],
            ..Self::default()
        }
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0. }
}

/// A round dead zone keeps the direction of a push. One per axis would swallow the smaller half of a diagonal.
fn stick(at: [f32; 2], dead: f32) -> [i16; 2] {
    let [x, y] = at.map(finite);
    let dead = finite(dead).clamp(0., 0.9);
    let reach = x.hypot(y);
    if reach <= dead {
        return [0, 0];
    }
    let gain = (reach - dead) / ((1. - dead) * reach);
    [x, y].map(|v| ((v * gain).clamp(-1., 1.) * 32767.).round() as i16)
}

fn trigger(value: f32, rest: f32, full: f32) -> u8 {
    let rest = finite(rest).clamp(0., 0.9);
    let full = finite(full).clamp(rest + 0.05, 1.);
    (((finite(value) - rest) / (full - rest)).clamp(0., 1.) * 255.).round() as u8
}

impl RawPad {
    pub fn to_state(&self, tuning: &Tuning) -> PadState {
        let [left_x, left_y] = stick(self.left, tuning.left_dead);
        let [right_x, right_y] = stick(self.right, tuning.right_dead);
        let pull = |v| trigger(v, tuning.trigger_rest, tuning.trigger_full);
        PadState {
            buttons: self.buttons & button::ALL,
            left_trigger: pull(self.left_trigger),
            right_trigger: pull(self.right_trigger),
            left_x,
            left_y,
            right_x,
            right_y,
        }
    }

    /// Two devices in one player's hands: every button counts, and the stick or trigger that is pushed further.
    pub(crate) fn merge(self, other: Self) -> Self {
        let further = |a: [f32; 2], b: [f32; 2]| {
            if b[0].hypot(b[1]) > a[0].hypot(a[1]) {
                b
            } else {
                a
            }
        };
        Self {
            buttons: self.buttons | other.buttons,
            left: further(self.left, other.left),
            right: further(self.right, other.right),
            left_trigger: self.left_trigger.max(other.left_trigger),
            right_trigger: self.right_trigger.max(other.right_trigger),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(x: f32, y: f32, dead: f32) -> [i16; 2] {
        let tuning = Tuning {
            left_dead: dead,
            ..Tuning::default()
        };
        let pad = RawPad {
            left: [x, y],
            ..RawPad::default()
        };
        let s = pad.to_state(&tuning);
        [s.left_x, s.left_y]
    }

    #[test]
    fn sticks_reach_both_ends_and_up_is_positive() {
        assert_eq!(left(1., 0., 0.), [32767, 0]);
        assert_eq!(left(-1., 0., 0.), [-32767, 0]);
        assert_eq!(left(0., 1., 0.), [0, 32767]);
        assert_eq!(left(0.5, -0.25, 0.), [16384, -8192]);
        assert_eq!(left(f32::NAN, 7., 0.), [0, 32767]);
    }

    #[test]
    fn the_dead_zone_is_round_and_starts_again_from_zero() {
        assert_eq!(left(0.2, 0., 0.2), [0, 0]);
        assert_eq!(left(1., 0., 0.2), [32767, 0]);
        assert_eq!(left(0.6, 0., 0.2), [16384, 0]);
        // Each half is inside 0.2, but the push is not. Its direction stays.
        let [x, y] = left(0.18, 0.18, 0.2);
        assert!(x > 0 && x == y);
        // A setting out of range cannot divide by zero.
        assert_eq!(left(1., 0., 5.), [32767, 0]);
        assert_eq!(left(0.5, 0., f32::NAN), [16384, 0]);
    }

    #[test]
    fn triggers_scale_between_rest_and_full() {
        assert_eq!(
            [0., 0.5, 1., 2., f32::NAN].map(|v| trigger(v, 0., 1.)),
            [0, 128, 255, 255, 0]
        );
        assert_eq!([0.1, 0.5, 0.9].map(|v| trigger(v, 0.1, 0.9)), [0, 128, 255]);
        assert_eq!(trigger(1., 1., 0.), 255);
    }

    #[test]
    fn home_and_unknown_bits_never_reach_the_game() {
        let pad = RawPad {
            buttons: 0xffff,
            ..RawPad::default()
        };
        assert_eq!(pad.to_state(&Tuning::default()).buttons, 0xf3ff);
    }
}
