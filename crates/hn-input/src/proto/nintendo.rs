//! What Nintendo's controllers have in common: one numbering of the buttons, on the Switch 1 and the Switch 2, and HD
//! rumble with two bands.
//!
//! Nintendo prints A on the right and B at the bottom, X on top and Y on the left. The game wants a button's place, so
//! Nintendo's B is XInput's A and so on, which leaves every action under the same finger as on an Xbox controller.
use super::{Motors, RawPad, mapped, share};
use crate::{Motion, button};

pub const Y: u32 = 0x1;
pub const X: u32 = 0x2;
pub const B: u32 = 0x4;
pub const A: u32 = 0x8;
pub const RIGHT_SR: u32 = 0x10;
pub const RIGHT_SL: u32 = 0x20;
pub const R: u32 = 0x40;
pub const ZR: u32 = 0x80;
pub const MINUS: u32 = 0x100;
pub const PLUS: u32 = 0x200;
pub const RIGHT_STICK: u32 = 0x400;
pub const LEFT_STICK: u32 = 0x800;
pub const HOME: u32 = 0x1000;
pub const CAPTURE: u32 = 0x2000;
pub const DOWN: u32 = 0x1_0000;
pub const UP: u32 = 0x2_0000;
pub const RIGHT: u32 = 0x4_0000;
pub const LEFT: u32 = 0x8_0000;
pub const LEFT_SR: u32 = 0x10_0000;
pub const LEFT_SL: u32 = 0x20_0000;
pub const L: u32 = 0x40_0000;
pub const ZL: u32 = 0x80_0000;
/// Whatever a Joy-Con's half of the numbering is.
pub const LEFT_HALF: u32 = 0xff_0000 | MINUS | LEFT_STICK | CAPTURE;
pub const RIGHT_HALF: u32 = 0xff | PLUS | RIGHT_STICK | HOME;

/// Halo's four players' lights: the Switch's own patterns, 1, 2, 3 or 4 lit. All four blink on one that waits.
pub fn lights(player: Option<usize>) -> u8 {
    player.map_or(0xf0, |p| [0x01, 0x03, 0x07, 0x0f][p % 4])
}

fn pad(buttons: u16, bits: u32, left: [f32; 2], right: [f32; 2]) -> RawPad {
    RawPad {
        buttons,
        left,
        right,
        left_trigger: f32::from(u8::from(bits & ZL != 0)),
        right_trigger: f32::from(u8::from(bits & ZR != 0)),
    }
}

/// A Pro Controller, or two Joy-Cons.
pub fn whole(bits: u32, left: [f32; 2], right: [f32; 2]) -> RawPad {
    const MAP: [(u32, u16); 15] = [
        (B, button::A),
        (A, button::B),
        (Y, button::X),
        (X, button::Y),
        (L, button::LEFT_SHOULDER),
        (R, button::RIGHT_SHOULDER),
        (LEFT_STICK, button::LEFT_THUMB),
        (RIGHT_STICK, button::RIGHT_THUMB),
        (PLUS, button::START),
        (MINUS, button::BACK),
        (UP, button::UP),
        (DOWN, button::DOWN),
        (LEFT, button::LEFT),
        (RIGHT, button::RIGHT),
        (HOME, button::GUIDE),
    ];
    pad(mapped(bits, &MAP), bits, left, right)
}

/// One Joy-Con across both hands, its rail away from the player: the left one is turned a quarter to the left, the right
/// one a quarter to the right, and buttons and stick turn with it. The rail's SL and SR are the shoulder buttons.
pub fn sideways(bits: u32, right: bool, stick: [f32; 2]) -> RawPad {
    const LEFT_MAP: [(u32, u16); 8] = [
        (LEFT, button::A),
        (DOWN, button::B),
        (UP, button::X),
        (RIGHT, button::Y),
        (L | LEFT_SL, button::LEFT_SHOULDER),
        (LEFT_SR, button::RIGHT_SHOULDER),
        (LEFT_STICK, button::LEFT_THUMB),
        // Its only small button. Without a Start nobody could open the match's menu with it.
        (MINUS, button::START),
    ];
    const RIGHT_MAP: [(u32, u16); 9] = [
        (A, button::A),
        (X, button::B),
        (B, button::X),
        (Y, button::Y),
        (RIGHT_SL, button::LEFT_SHOULDER),
        (R | RIGHT_SR, button::RIGHT_SHOULDER),
        (RIGHT_STICK, button::LEFT_THUMB),
        (PLUS, button::START),
        (HOME, button::GUIDE),
    ];
    let buttons = if right {
        mapped(bits, &RIGHT_MAP)
    } else {
        mapped(bits, &LEFT_MAP)
    };
    pad(buttons, bits, turn(right, stick), [0.; 2])
}
fn turn(right: bool, [x, y]: [f32; 2]) -> [f32; 2] {
    if right { [y, -x] } else { [-y, x] }
}
/// The sensor of a Joy-Con that is held sideways.
pub fn motion_sideways(right: bool, m: Motion) -> Motion {
    let turned = |[x, y, z]: [f32; 3]| {
        let [x, y] = turn(right, [x, y]);
        [x, y, z]
    };
    Motion {
        gravity: turned(m.gravity),
        turning: turned(m.turning),
    }
}

/// Where the two motors of an Xbox controller are felt: a low and a high hum.
pub const LOW_HZ: f32 = 160.;
pub const HIGH_HZ: f32 = 320.;
/// How strong the two bands are, 0 to 1. Together they never pass 0.98, the Switch's own limit for its actuators.
pub fn bands(motors: Motors) -> [f32; 2] {
    let (low, high) = (share(motors.low), share(motors.high));
    let gain = 0.98 / (low + high).max(1.);
    [low * gain, high * gain]
}

/// Which way a stick of raw numbers points. Every controller has its own middle and reach.
#[derive(Clone, Copy, Debug)]
pub struct Stick {
    middle: [f32; 2],
    /// Travel below and above the middle, for each axis.
    reach: [[f32; 2]; 2],
    source: Source,
}
/// Where a calibration comes from. The later ones win.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// Nothing known: the first report says where the middle is, and the reach grows with what the stick shows.
    #[default]
    Unseen,
    Guess,
    Factory,
    /// Made by the player on a console.
    Player,
}
impl Default for Stick {
    fn default() -> Self {
        Self {
            middle: [2048.; 2],
            reach: [[1200.; 2]; 2],
            source: Source::Unseen,
        }
    }
}
impl Stick {
    /// Takes a calibration if it makes sense and is no worse than what is known.
    pub fn calibrate(
        &mut self,
        middle: [u16; 2],
        below: [u16; 2],
        above: [u16; 2],
        source: Source,
    ) -> bool {
        let fine = middle.iter().all(|m| (1500..=2600).contains(m))
            && below.iter().chain(&above).all(|r| (400..=2048).contains(r));
        if fine && source >= self.source {
            self.middle = middle.map(f32::from);
            self.reach = [0, 1].map(|a| [f32::from(below[a]), f32::from(above[a])]);
            self.source = source;
        }
        fine
    }
    /// Keeps the typical values and learns nothing: for a controller whose own are worthless.
    pub fn typical(&mut self) {
        *self = Self {
            source: Source::Guess,
            ..Self::default()
        };
    }
    /// The mean travel in raw numbers.
    pub fn travel(&self) -> f32 {
        self.reach.iter().flatten().sum::<f32>() / 4.
    }
    /// -1 to 1, up positive.
    pub fn read(&mut self, raw: [u16; 2]) -> [f32; 2] {
        let raw = raw.map(f32::from);
        if self.source == Source::Unseen {
            // A stick that is held while the controller connects is off until it connects again.
            self.source = Source::Guess;
            if raw.iter().all(|r| (r - 2048.).abs() <= 500.) {
                self.middle = raw;
            }
        }
        [0, 1].map(|a| {
            let off = raw[a] - self.middle[a];
            let reach = &mut self.reach[a][usize::from(off > 0.)];
            if self.source == Source::Guess {
                *reach = reach.max(off.abs());
            }
            (off / *reach).clamp(-1., 1.)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_go_by_their_place_and_not_by_their_letter() {
        let place = |bits| whole(bits, [0.; 2], [0.; 2]).buttons;
        // Nintendo's bottom button is B, and the bottom button is XInput's A.
        assert_eq!(
            [B, A, Y, X].map(place),
            [button::A, button::B, button::X, button::Y]
        );
        assert_eq!(
            place(HOME | PLUS | MINUS),
            button::GUIDE | button::START | button::BACK
        );
        assert_eq!(place(CAPTURE | RIGHT_SL | LEFT_SR), 0);
        let pulled = whole(ZL, [0.1, 0.2], [0.3, 0.4]);
        assert_eq!(
            (pulled.left_trigger, pulled.right_trigger, pulled.buttons),
            (1., 0., 0)
        );
        assert_eq!((pulled.left, pulled.right), ([0.1, 0.2], [0.3, 0.4]));
        // Every button of the whole controller has one place of its own.
        let all: u32 = (0..24)
            .filter(|b| place(1 << b) != 0)
            .map(|b| place(1 << b).count_ones())
            .sum();
        assert_eq!(all, 15);
    }

    #[test]
    fn a_joy_con_on_its_side_turns_buttons_and_stick_together() {
        // Upright, "up" on the stick points at the Up button. That must stay so when both are turned.
        for (right, up_button, up_place) in [(false, UP, button::X), (true, X, button::B)] {
            let pad = sideways(up_button, right, [0., 1.]);
            assert_eq!(pad.buttons, up_place);
            // The left one's top points left, the right one's to the right.
            assert_eq!(pad.left, if right { [1., 0.] } else { [-1., 0.] });
        }
        assert_eq!(sideways(DOWN, false, [0., -1.]).left, [1., 0.]);
        assert_eq!(sideways(LEFT_SL | LEFT_SR, false, [0.; 2]).buttons, 0x300);
        assert_eq!(
            sideways(RIGHT_SL, true, [0.; 2]).buttons,
            button::LEFT_SHOULDER
        );
        assert_eq!(sideways(RIGHT_STICK | PLUS, true, [0.; 2]).buttons, 0x50);
        let m = Motion {
            gravity: [0., 1., -1.],
            turning: [1., 0., 2.],
        };
        assert_eq!(motion_sideways(true, m).gravity, [1., 0., -1.]);
        assert_eq!(motion_sideways(false, m).turning, [0., 1., 2.]);
    }

    #[test]
    fn a_stick_is_measured_from_its_own_middle() {
        let mut s = Stick::default();
        assert!(s.calibrate([2000, 2100], [1000, 1100], [1200, 1300], Source::Factory));
        assert_eq!(s.read([2000, 2100]), [0., 0.]);
        assert_eq!(s.read([1500, 3400]), [-0.5, 1.]);
        assert_eq!(s.read([4095, 0]), [1., -1.]);
        // The player's own wins, whichever comes first. Nonsense changes nothing.
        assert!(s.calibrate([2048; 2], [1000; 2], [1000; 2], Source::Player));
        s.calibrate([2000; 2], [1200; 2], [1200; 2], Source::Factory);
        assert!(!s.calibrate([4095; 2], [4095; 2], [4095; 2], Source::Player));
        assert_eq!(s.read([2548, 2048]), [0.5, 0.]);
        assert_eq!(s.travel(), 1000.);
    }

    #[test]
    fn an_unknown_stick_learns_its_middle_and_reach() {
        let mut s = Stick::default();
        assert_eq!(s.read([2148, 1998]), [0., 0.]);
        assert_eq!(s.read([2748, 1998]), [0.5, 0.]);
        assert_eq!(s.read([3748, 1998]), [1., 0.]); // further than thought
        assert_eq!(s.read([2948, 1998]), [0.5, 0.]);
        // Held at the first report: that is not the middle.
        assert_eq!(Stick::default().read([3248, 2048]), [1., 0.]);
    }

    #[test]
    fn the_two_bands_stay_below_the_limit() {
        let both = bands(Motors {
            low: 65535,
            high: 65535,
        });
        assert_eq!(both, [0.49, 0.49]);
        assert_eq!(
            bands(Motors {
                low: 65535,
                high: 0
            }),
            [0.98, 0.]
        );
        assert_eq!([Some(0), Some(3), None].map(lights), [1, 15, 0xf0]);
    }
}
