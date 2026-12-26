//! Keyboard and mouse as a controller.
use crate::{RawPad, button};
use std::{collections::HashSet, time::Duration};

/// A key by its USB HID number (Apple's `GCKeyCode`; it names the place on the keyboard, not the letter), or a mouse
/// button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Key(u16),
    MouseLeft,
    MouseRight,
    MouseMiddle,
}

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// [`button`] bits.
    Button(u16),
    /// Pushes the left stick: right and up are positive.
    Move(i8, i8),
    LeftTrigger,
    RightTrigger,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bindings {
    pub keys: Vec<(Key, Action)>,
    /// Mouse counts per second that push the right stick all the way.
    pub mouse_full_speed: f32,
}
impl Default for Bindings {
    /// The keys a Halo player on a computer expects, for the engines' standard controller layout.
    fn default() -> Self {
        use Action::*;
        use Key::Key as K;
        Self {
            keys: vec![
                (K(0x1a), Move(0, 1)),                     // W
                (K(0x16), Move(0, -1)),                    // S
                (K(0x04), Move(-1, 0)),                    // A
                (K(0x07), Move(1, 0)),                     // D
                (K(0x2c), Button(button::A)),              // Space: jump
                (K(0x09), Button(button::B)),              // F: melee
                (K(0x14), Button(button::X)),              // Q: equipment
                (K(0x1e), Button(button::Y)),              // 1: change weapon
                (K(0x08), Button(button::RIGHT_SHOULDER)), // E: action
                (K(0x15), Button(button::RIGHT_SHOULDER)), // R: reload
                (K(0x19), Button(button::LEFT_SHOULDER)),  // V: left reload, grenade type
                (K(0x0a), LeftTrigger),                    // G: grenade
                (K(0x06), Button(button::LEFT_THUMB)),     // C: crouch
                (K(0xe0), Button(button::LEFT_THUMB)),     // left Control: crouch
                (K(0x1d), Button(button::RIGHT_THUMB)),    // Z: zoom
                (K(0x29), Button(button::START)),          // Escape
                (K(0x28), Button(button::START)),          // Return
                (K(0x2b), Button(button::BACK)),           // Tab: scores
                (K(0x52), Button(button::UP)),
                (K(0x51), Button(button::DOWN)),
                (K(0x50), Button(button::LEFT)),
                (K(0x4f), Button(button::RIGHT)),
                (Key::MouseLeft, RightTrigger),                 // fire
                (Key::MouseRight, Button(button::RIGHT_THUMB)), // zoom
                (Key::MouseMiddle, LeftTrigger),                // grenade
            ],
            mouse_full_speed: 2000.,
        }
    }
}

#[derive(Default)]
pub(crate) struct Keyboard {
    pub bindings: Bindings,
    held: HashSet<Key>,
    /// Mouse travel since the last step, and the stick position the step before made of it.
    travel: [f32; 2],
    look: [f32; 2],
    stepping: bool,
}
impl Keyboard {
    pub fn key(&mut self, key: Key, down: bool) {
        if down {
            self.held.insert(key);
        } else {
            self.held.remove(&key);
        }
    }
    pub fn release(&mut self) {
        self.held.clear();
        self.travel = [0.; 2];
        self.look = [0.; 2];
    }
    /// True when steps have to start.
    pub fn moved(&mut self, x: f32, y: f32) -> bool {
        self.travel[0] += x;
        self.travel[1] += y;
        !std::mem::replace(&mut self.stepping, true)
    }
    /// Turns the travel of the last `time` into a stick position. False when the mouse has come to rest.
    pub fn step(&mut self, time: Duration) -> bool {
        let full = self.bindings.mouse_full_speed.max(1.) * time.as_secs_f32().max(0.001);
        let [x, y] = std::mem::take(&mut self.travel).map(|v| v / full);
        // Past full speed the direction stays: a stick cannot go further than its rim.
        let over = x.hypot(y).max(1.);
        self.look = [x / over, y / over];
        self.stepping = self.look != [0., 0.];
        self.stepping
    }
    pub fn raw(&self) -> RawPad {
        let mut pad = RawPad {
            right: self.look,
            ..RawPad::default()
        };
        let mut push = [0i8; 2];
        for &(key, action) in &self.bindings.keys {
            if !self.held.contains(&key) {
                continue;
            }
            match action {
                Action::Button(bits) => pad.buttons |= bits,
                Action::Move(x, y) => {
                    push[0] += x;
                    push[1] += y;
                }
                Action::LeftTrigger => pad.left_trigger = 1.,
                Action::RightTrigger => pad.right_trigger = 1.,
            }
        }
        let [x, y] = push.map(|v| f32::from(v.signum()));
        let reach = x.hypot(y).max(1.);
        pad.left = [x / reach, y / reach];
        pad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_push_the_stick_as_a_thumb_would() {
        let mut k = Keyboard::default();
        k.key(Key::Key(0x1a), true);
        assert_eq!(k.raw().left, [0., 1.]);
        k.key(Key::Key(0x07), true);
        let [x, y] = k.raw().left;
        assert!((x - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3 && x == y);
        k.key(Key::Key(0x16), true); // forwards and backwards together
        assert_eq!(k.raw().left, [1., 0.]);
        k.key(Key::MouseLeft, true);
        k.key(Key::Key(0x2c), true);
        assert_eq!((k.raw().right_trigger, k.raw().buttons), (1., button::A));
        k.release();
        assert_eq!(k.raw(), RawPad::default());
    }

    #[test]
    fn mouse_speed_becomes_stick_and_rest_becomes_rest() {
        let mut k = Keyboard::default();
        assert!(k.moved(4., 0.));
        assert!(!k.moved(4., 0.)); // steps are already running
        assert!(k.step(Duration::from_millis(8)));
        assert!((k.raw().right[0] - 0.5).abs() < 1e-3);
        // The same speed over a longer step is the same push.
        k.moved(16., 0.);
        k.step(Duration::from_millis(16));
        assert!((k.raw().right[0] - 0.5).abs() < 1e-3);
        k.moved(3000., 4000.);
        k.step(Duration::from_millis(8));
        let [x, y] = k.raw().right;
        assert!((x - 0.6).abs() < 1e-3 && (y - 0.8).abs() < 1e-3);
        assert!(!k.step(Duration::from_millis(8)));
        assert_eq!(k.raw().right, [0., 0.]);
        assert!(k.moved(1., 1.));
    }
}
