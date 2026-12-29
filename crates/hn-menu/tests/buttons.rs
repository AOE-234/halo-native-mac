//! From the button under the finger to the button the engine hears: every kind of controller, every layout a player can
//! choose, every button. Scripted matches put their buttons in behind the players' settings, so no match can show this.
//! What a chord does (the D-pad with the trigger, the sniper's second view, a controller that lacks a button) is in room.rs.
use hn_abi::services::PadState;
use hn_input::{Control as B, Kind};
use hn_menu::{Control as C, Device, PadStyle, Seat};

/// Kinds that somebody can play a match with. One Joy-Con alone cannot fire.
const KINDS: [Kind; 13] = [
    Kind::Xbox,
    Kind::Xbox360,
    Kind::DualSense,
    Kind::DualShock4,
    Kind::DualShock3,
    Kind::SwitchPro,
    Kind::JoyCons,
    Kind::Switch2Pro,
    Kind::GameCube,
    Kind::JoyCons2,
    Kind::Steam,
    Kind::Generic,
    Kind::KeyboardMouse,
];

/// What the engines' standard layout calls these. Zoom is the right stick's click there, and the grenade the left trigger.
const ZOOM: (u16, u8, u8) = (C::RIGHT_CLICK, 0, 0);
const GRENADE: (u16, u8, u8) = (0, 255, 0);
const FIRE: (u16, u8, u8) = (0, 0, 255);

/// What the engine has to hear, for each button of the controller. Written down from the settings page, not from the code:
/// "Scope" is on the left trigger or on the stick, "Swap bumpers and triggers" exchanges both pairs first.
fn wanted(button: B, scope_on_stick: bool, swapped: bool) -> (u16, u8, u8) {
    let only = |bit| (bit, 0, 0);
    match button {
        B::South => only(C::SOUTH),
        B::East => only(C::EAST),
        B::West => only(C::WEST),
        B::North => only(C::NORTH),
        B::Up => only(C::UP),
        B::Down => only(C::DOWN),
        B::Left => only(C::LEFT),
        B::Right => only(C::RIGHT),
        B::View => only(C::VIEW),
        B::LeftStick => only(C::LEFT_CLICK),
        // Opens the app's own menu. The game never hears of it.
        B::Menu => (0, 0, 0),
        B::RightStick if scope_on_stick => ZOOM,
        B::RightStick => GRENADE,
        B::LeftTrigger if swapped => only(C::LB),
        B::RightTrigger if swapped => only(C::RB),
        B::RightShoulder if swapped => FIRE,
        B::RightTrigger => FIRE,
        B::RightShoulder => only(C::RB),
        B::LeftShoulder if !swapped => only(C::LB),
        // What is left is the trigger, wherever it is now.
        B::LeftShoulder | B::LeftTrigger if scope_on_stick => GRENADE,
        B::LeftShoulder | B::LeftTrigger => ZOOM,
    }
}

fn pressed(button: B) -> PadState {
    let mut pad = PadState::default();
    match button {
        B::LeftTrigger => pad.left_trigger = 255,
        B::RightTrigger => pad.right_trigger = 255,
        _ => pad.buttons = button.bit().unwrap(),
    }
    pad
}

/// One controller at sixty looks a second.
struct Hand {
    seat: Seat,
    style: PadStyle,
    now: f64,
}
impl Hand {
    fn new(kind: Kind, style: &PadStyle) -> Self {
        let device = Device {
            kind: Some(kind),
            ..Default::default()
        };
        let mut hand = Self {
            seat: Seat::new(device),
            style: style.clone(),
            now: 0.,
        };
        hand.hold(PadState::default(), 30);
        hand
    }
    /// What the engine hears at each of these looks.
    fn hold(&mut self, pad: PadState, looks: usize) -> Vec<PadState> {
        self.seat.device.pad = pad;
        let look = |_| {
            self.now += 1. / 60.;
            self.seat.route(&self.style, self.now)
        };
        (0..looks).map(look).collect()
    }
}

/// All sixteen ways the four switches can stand.
fn layouts() -> impl Iterator<Item = PadStyle> {
    (0..16).map(|n| PadStyle {
        classic_scope: n & 1 != 0,
        swap_shoulders: n & 2 != 0,
        swap_sticks: n & 4 != 0,
        invert: n & 8 != 0,
        ..Default::default()
    })
}

#[test]
fn every_button_is_what_the_settings_say_on_every_controller() {
    let mut tried = 0;
    for kind in KINDS {
        for style in layouts() {
            for button in B::ALL.into_iter().filter(|b| kind.glyph(*b).is_some()) {
                let at = format!("{button:?} on {kind:?} with {style:?}");
                let mut hand = Hand::new(kind, &style);
                let want = wanted(button, style.classic_scope, style.swap_shoulders);
                for (look, p) in hand.hold(pressed(button), 60).into_iter().enumerate() {
                    let heard = (p.buttons, p.left_trigger, p.right_trigger);
                    assert_eq!(heard, want, "{at}, look {look}");
                }
                // And nothing stays behind once it is let go of.
                let after = hand.hold(PadState::default(), 60);
                assert_eq!(after[59], PadState::default(), "after {at}");
                tried += 1;
            }
        }
    }
    // Sixteen buttons, and one of the thirteen has three fewer.
    assert!(tried >= 16 * (13 * 16 - 5), "{tried} tried");
}

/// The fault of 27 December: a quick pull was passed on as quick as it was, which steps the scope on and leaves it there.
/// The engines take a press as a long one, whose end lets go of the scope, from 20 of 60 steps on.
#[test]
fn a_quick_pull_never_leaves_the_scope_in_wherever_the_scope_is() {
    for kind in KINDS {
        for style in layouts().filter(|s| !s.classic_scope) {
            let button = match style.swap_shoulders {
                true => B::LeftShoulder,
                false => B::LeftTrigger,
            };
            for looks in 1..=12 {
                let mut hand = Hand::new(kind, &style);
                let mut heard = hand.hold(pressed(button), looks);
                heard.extend(hand.hold(PadState::default(), 90));
                let zoom = |p: &&PadState| p.buttons & C::RIGHT_CLICK != 0;
                let long = heard
                    .iter()
                    .skip_while(|p| !zoom(p))
                    .take_while(zoom)
                    .count();
                assert!(long > 20, "{looks} looks on {kind:?}: {long}, {style:?}");
            }
        }
    }
}

#[test]
fn both_sticks_go_where_the_settings_say() {
    const FULL: i16 = i16::MAX;
    for style in layouts() {
        let mut hand = Hand::new(Kind::Xbox, &style);
        let mut heard = |left: (i16, i16), right: (i16, i16)| {
            let pad = PadState {
                left_x: left.0,
                left_y: left.1,
                right_x: right.0,
                right_y: right.1,
                ..PadState::default()
            };
            let p = hand.hold(pad, 1)[0];
            ((p.left_x, p.left_y), (p.right_x, p.right_y))
        };
        // Up and to the side with one thumb. Only looking up and down can be turned round.
        let up = if style.invert { -FULL } else { FULL };
        let (walk, look) = ((0, FULL), (0, up));
        if style.swap_sticks {
            assert_eq!(heard((0, 0), (0, FULL)), (walk, (0, 0)), "{style:?}");
            assert_eq!(heard((0, FULL), (0, 0)), ((0, 0), look), "{style:?}");
            assert_eq!(heard((FULL, 0), (0, 0)), ((0, 0), (FULL, 0)), "{style:?}");
        } else {
            assert_eq!(heard((0, FULL), (0, 0)), (walk, (0, 0)), "{style:?}");
            assert_eq!(heard((0, 0), (0, FULL)), ((0, 0), look), "{style:?}");
            assert_eq!(heard((0, 0), (FULL, 0)), ((0, 0), (FULL, 0)), "{style:?}");
        }
    }
}
