//! Which kind of controller somebody holds, and what is printed on it, so that a menu names the button that is really
//! under the thumb. The game goes by a button's place ([`Control::South`] is XInput's A on every controller); what is
//! printed there differs: A on an Xbox controller, B on a Nintendo one, a cross on a PlayStation one.
//! After Smash Native's `pad_glyph.h`.
use crate::button;

/// The six makes a menu has pictures for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Family {
    Xbox,
    PlayStation,
    Switch,
    Switch2,
    #[default]
    Generic,
    KeyboardMouse,
}

/// The controller itself, as closely as it can be told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    Xbox,
    Xbox360,
    DualSense,
    DualShock4,
    DualShock3,
    SwitchPro,
    JoyCons,
    /// One Joy-Con alone, held sideways.
    JoyConLeft,
    JoyConRight,
    Switch2Pro,
    GameCube,
    JoyCons2,
    JoyCon2Left,
    JoyCon2Right,
    Steam,
    /// Of an unknown make: its letters may be anywhere, so its buttons are named by their place.
    #[default]
    Generic,
    KeyboardMouse,
}

/// A button by its place, as XInput has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    South,
    East,
    West,
    North,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    /// XInput's Start.
    Menu,
    /// XInput's Back.
    View,
    LeftStick,
    RightStick,
    Up,
    Down,
    Left,
    Right,
}

impl Control {
    pub const ALL: [Self; 16] = {
        use Control::*;
        [
            South,
            East,
            West,
            North,
            LeftShoulder,
            RightShoulder,
            LeftTrigger,
            RightTrigger,
            Menu,
            View,
            LeftStick,
            RightStick,
            Up,
            Down,
            Left,
            Right,
        ]
    };
    /// The [`button`] bit; `None` for the triggers.
    pub fn bit(self) -> Option<u16> {
        Some(match self {
            Self::South => button::A,
            Self::East => button::B,
            Self::West => button::X,
            Self::North => button::Y,
            Self::LeftShoulder => button::LEFT_SHOULDER,
            Self::RightShoulder => button::RIGHT_SHOULDER,
            Self::LeftTrigger | Self::RightTrigger => return None,
            Self::Menu => button::START,
            Self::View => button::BACK,
            Self::LeftStick => button::LEFT_THUMB,
            Self::RightStick => button::RIGHT_THUMB,
            Self::Up => button::UP,
            Self::Down => button::DOWN,
            Self::Left => button::LEFT,
            Self::Right => button::RIGHT,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// As printed, short enough for a round button: `A`, `✕`, `ZL`, `+`.
    pub label: &'static str,
    /// To be read aloud, or used in a sentence: "Cross", "the bottom button".
    pub spoken: &'static str,
    /// The name of macOS's own picture (an SF Symbol), where it has one.
    pub symbol: Option<&'static str>,
}
const fn glyph(label: &'static str, spoken: &'static str, symbol: &'static str) -> Glyph {
    let symbol = if symbol.is_empty() {
        None
    } else {
        Some(symbol)
    };
    Glyph {
        label,
        spoken,
        symbol,
    }
}

const LEFT_CLICK: Glyph = glyph("LS", "the left stick", "l.joystick.press.down");
const RIGHT_CLICK: Glyph = glyph("RS", "the right stick", "r.joystick.press.down");

fn has(text: &str, parts: &[&str]) -> bool {
    parts.iter().any(|p| text.contains(p))
}

impl Kind {
    pub fn family(self) -> Family {
        use Kind::*;
        match self {
            Xbox | Xbox360 => Family::Xbox,
            DualSense | DualShock4 | DualShock3 => Family::PlayStation,
            SwitchPro | JoyCons | JoyConLeft | JoyConRight => Family::Switch,
            Switch2Pro | GameCube | JoyCons2 | JoyCon2Left | JoyCon2Right => Family::Switch2,
            Steam | Generic => Family::Generic,
            KeyboardMouse => Family::KeyboardMouse,
        }
    }

    /// From any name a controller goes by. What says nothing known is [`Kind::Generic`], never an Xbox controller.
    pub fn from_name(name: &str) -> Self {
        let name = &name.to_lowercase();
        let two = has(name, &["switch 2", "joy-con 2", "controller 2"]);
        if name.contains("joy-con") {
            match (
                two,
                has(name, &["(l/r)"]),
                has(name, &["(l)"]),
                has(name, &["(r)"]),
            ) {
                (false, false, true, _) => Self::JoyConLeft,
                (false, false, _, true) => Self::JoyConRight,
                (false, ..) => Self::JoyCons,
                (true, false, true, _) => Self::JoyCon2Left,
                (true, false, _, true) => Self::JoyCon2Right,
                (true, ..) => Self::JoyCons2,
            }
        } else if two {
            Self::Switch2Pro
        } else if name.contains("gamecube") {
            Self::GameCube
        } else if has(name, &["dualsense", "ps5"]) {
            Self::DualSense
        } else if has(name, &["dualshock 3", "playstation(r)3", "sixaxis", "ps3"]) {
            Self::DualShock3
        } else if has(name, &["dualshock", "playstation", "ps4"]) {
            Self::DualShock4
        } else if name.contains("steam controller") {
            Self::Steam
        } else if name.contains("360") && has(name, &["xbox", "x-box"]) {
            Self::Xbox360
        } else if has(name, &["xbox", "x-box"]) {
            Self::Xbox
        } else if has(name, &["switch", "pro controller", "nintendo"]) {
            Self::SwitchPro
        } else {
            Self::Generic
        }
    }

    /// A controller of Apple's framework: its product category says what it is, its name is only the maker's word.
    pub fn from_category(category: &str, name: &str) -> Self {
        match Self::from_name(category) {
            Self::Generic => match Self::from_name(name) {
                // A pad that only calls itself so ("for Switch") has its own letters.
                Self::Xbox | Self::Xbox360 => Self::Xbox,
                _ => Self::Generic,
            },
            kind => kind,
        }
    }

    /// A pad read from its own USB or Bluetooth reports. `nintendo`: it speaks Nintendo's protocol, or has its button
    /// order.
    pub fn from_device(vendor: u16, product: u16, name: &str, nintendo: bool) -> Self {
        match (vendor, product) {
            (0x057e, 0x2006) => Self::JoyConLeft,
            (0x057e, 0x2007) => Self::JoyConRight,
            (0x057e, 0x200e) => Self::JoyCons,
            (0x057e, 0x2066) => Self::JoyCon2Right,
            (0x057e, 0x2067) => Self::JoyCon2Left,
            (0x057e, 0x2069) => Self::Switch2Pro,
            (0x057e, 0x2073) => Self::GameCube,
            (0x057e, _) => Self::SwitchPro,
            (0x054c, 0x0268) => Self::DualShock3,
            (0x054c, 0x0ce6 | 0x0df2) => Self::DualSense,
            (0x054c, _) => Self::DualShock4,
            (0x045e, 0x028e) => Self::Xbox360,
            (0x045e, _) => Self::Xbox,
            (0x28de, 0x1102 | 0x1106 | 0x1142) => Self::Steam,
            _ if nintendo => Self::SwitchPro,
            _ => Self::from_name(name),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Xbox => "Xbox controller",
            Self::Xbox360 => "Xbox 360 controller",
            Self::DualSense => "DualSense",
            Self::DualShock4 => "DualShock 4",
            Self::DualShock3 => "DualShock 3",
            Self::SwitchPro => "Switch Pro Controller",
            Self::JoyCons => "Joy-Con",
            Self::JoyConLeft => "Left Joy-Con",
            Self::JoyConRight => "Right Joy-Con",
            Self::Switch2Pro => "Switch 2 Pro Controller",
            Self::GameCube => "GameCube controller",
            Self::JoyCons2 => "Joy-Con 2",
            Self::JoyCon2Left => "Left Joy-Con 2",
            Self::JoyCon2Right => "Right Joy-Con 2",
            Self::Steam => "Steam Controller",
            Self::Generic => "Controller",
            Self::KeyboardMouse => "Keyboard and mouse",
        }
    }

    pub fn is_sideways(self) -> bool {
        use Kind::*;
        matches!(self, JoyConLeft | JoyConRight | JoyCon2Left | JoyCon2Right)
    }

    /// Which button means "yes" in a menu: the one marked A or with the cross. Nintendo prints A on the right.
    pub fn confirm(self) -> Control {
        match self.family() {
            Family::Switch | Family::Switch2 if !self.is_sideways() => Control::East,
            _ => Control::South,
        }
    }
    /// Which button means "back".
    pub fn cancel(self) -> Control {
        match self.confirm() {
            Control::South => Control::East,
            _ => Control::South,
        }
    }

    /// What is printed on the button at that place. `None` when the controller has no such button.
    pub fn glyph(self, control: Control) -> Option<Glyph> {
        use Control::*;
        match (self, control) {
            (Self::KeyboardMouse, _) => return Some(key(control)),
            (_, Up) => return Some(glyph("↑", "up on the direction pad", "dpad.up.filled")),
            (_, Down) => return Some(glyph("↓", "down on the direction pad", "dpad.down.filled")),
            (_, Left) => return Some(glyph("←", "left on the direction pad", "dpad.left.filled")),
            (_, Right) => {
                return Some(glyph(
                    "→",
                    "right on the direction pad",
                    "dpad.right.filled",
                ));
            }
            _ => {}
        }
        if self.is_sideways() {
            let left = matches!(self, Self::JoyConLeft | Self::JoyCon2Left);
            return match control {
                South | East | West | North => Some(place(control)),
                LeftShoulder => Some(glyph("SL", "SL", "")),
                RightShoulder => Some(glyph("SR", "SR", "")),
                LeftStick => Some(glyph("Stick", "the stick", "")),
                // Its only small button is Start, whichever half it is: without one nobody could open a menu.
                Menu if left => Some(glyph("−", "Minus", "minus.circle")),
                Menu => Some(nintendo(Menu)),
                // Its own L and ZL, or R and ZR, lie under the player's palm.
                _ => None,
            };
        }
        Some(match self {
            Self::GameCube if matches!(control, View | LeftStick | RightStick) => return None,
            Self::GameCube if control == LeftTrigger => glyph("L", "L", ""),
            Self::GameCube if control == RightTrigger => glyph("R", "R", ""),
            Self::GameCube if control == LeftShoulder => glyph("ZL", "ZL", ""),
            Self::GameCube if control == RightShoulder => glyph("Z", "Z", ""),
            Self::GameCube if control == Menu => glyph("Start", "Start", ""),
            Self::Xbox360 if control == Menu => glyph("Start", "Start", ""),
            Self::Xbox360 if control == View => glyph("Back", "Back", ""),
            Self::DualShock4 if control == View => glyph("Share", "Share", ""),
            Self::DualShock3 if control == Menu => glyph("Start", "Start", ""),
            Self::DualShock3 if control == View => glyph("Select", "Select", ""),
            Self::Steam if control == RightStick => glyph("Pad", "the right pad", ""),
            // Its letters are an Xbox pad's.
            Self::Steam => xbox(control),
            _ => match self.family() {
                Family::Xbox => xbox(control),
                Family::PlayStation => sony(control),
                Family::Switch | Family::Switch2 => nintendo(control),
                Family::Generic | Family::KeyboardMouse => place(control),
            },
        })
    }
}

fn xbox(control: Control) -> Glyph {
    use Control::*;
    match control {
        South => glyph("A", "A", "a.circle"),
        East => glyph("B", "B", "b.circle"),
        West => glyph("X", "X", "x.circle"),
        North => glyph("Y", "Y", "y.circle"),
        LeftShoulder => glyph("LB", "LB", "lb.button.roundedbottom.horizontal"),
        RightShoulder => glyph("RB", "RB", "rb.button.roundedbottom.horizontal"),
        LeftTrigger => glyph("LT", "LT", "lt.button.roundedtop.horizontal"),
        RightTrigger => glyph("RT", "RT", "rt.button.roundedtop.horizontal"),
        Menu => glyph("Menu", "Menu", "line.3.horizontal.circle"),
        View => glyph("View", "View", "rectangle.on.rectangle.circle"),
        LeftStick => LEFT_CLICK,
        RightStick => RIGHT_CLICK,
        other => place(other),
    }
}
fn sony(control: Control) -> Glyph {
    use Control::*;
    match control {
        South => glyph("✕", "Cross", "xmark.circle"),
        East => glyph("○", "Circle", "circle.circle"),
        West => glyph("□", "Square", "square.circle"),
        North => glyph("△", "Triangle", "triangle.circle"),
        LeftShoulder => glyph("L1", "L1", "l1.button.roundedbottom.horizontal"),
        RightShoulder => glyph("R1", "R1", "r1.button.roundedbottom.horizontal"),
        LeftTrigger => glyph("L2", "L2", "l2.button.roundedtop.horizontal"),
        RightTrigger => glyph("R2", "R2", "r2.button.roundedtop.horizontal"),
        Menu => glyph("Options", "Options", ""),
        View => glyph("Create", "Create", ""),
        LeftStick => glyph("L3", "L3", "l.joystick.press.down"),
        RightStick => glyph("R3", "R3", "r.joystick.press.down"),
        other => place(other),
    }
}
fn nintendo(control: Control) -> Glyph {
    use Control::*;
    match control {
        South => glyph("B", "B", "b.circle"),
        East => glyph("A", "A", "a.circle"),
        West => glyph("Y", "Y", "y.circle"),
        North => glyph("X", "X", "x.circle"),
        LeftShoulder => glyph("L", "L", "l.button.roundedbottom.horizontal"),
        RightShoulder => glyph("R", "R", "r.button.roundedbottom.horizontal"),
        LeftTrigger => glyph("ZL", "ZL", "zl.button.roundedtop.horizontal"),
        RightTrigger => glyph("ZR", "ZR", "zr.button.roundedtop.horizontal"),
        Menu => glyph("+", "Plus", "plus.circle"),
        View => glyph("−", "Minus", "minus.circle"),
        LeftStick => LEFT_CLICK,
        RightStick => RIGHT_CLICK,
        other => place(other),
    }
}
fn place(control: Control) -> Glyph {
    use Control::*;
    match control {
        South => glyph("↓", "the bottom button", "circle.grid.cross.down.filled"),
        East => glyph("→", "the right button", "circle.grid.cross.right.filled"),
        West => glyph("←", "the left button", "circle.grid.cross.left.filled"),
        North => glyph("↑", "the top button", "circle.grid.cross.up.filled"),
        LeftShoulder => glyph("L1", "the left shoulder button", ""),
        RightShoulder => glyph("R1", "the right shoulder button", ""),
        LeftTrigger => glyph("L2", "the left trigger", ""),
        RightTrigger => glyph("R2", "the right trigger", ""),
        Menu => glyph("Start", "Start", ""),
        View => glyph("Select", "Select", ""),
        LeftStick => LEFT_CLICK,
        RightStick => RIGHT_CLICK,
        Up => glyph("↑", "up", "dpad.up.filled"),
        Down => glyph("↓", "down", "dpad.down.filled"),
        Left => glyph("←", "left", "dpad.left.filled"),
        Right => glyph("→", "right", "dpad.right.filled"),
    }
}
/// The keys of [`Bindings::default`].
fn key(control: Control) -> Glyph {
    use Control::*;
    match control {
        South => glyph("Space", "Space", ""),
        East => glyph("F", "F", ""),
        West => glyph("Q", "Q", ""),
        North => glyph("1", "1", ""),
        LeftShoulder => glyph("V", "V", ""),
        RightShoulder => glyph("E", "E", ""),
        LeftTrigger => glyph("G", "G", ""),
        RightTrigger => glyph("Click", "the left mouse button", "computermouse"),
        Menu => glyph("Esc", "Escape", "escape"),
        View => glyph("Tab", "Tab", ""),
        LeftStick => glyph("C", "C", ""),
        RightStick => glyph("Z", "Z", ""),
        Up => glyph("↑", "the up arrow key", "arrow.up"),
        Down => glyph("↓", "the down arrow key", "arrow.down"),
        Left => glyph("←", "the left arrow key", "arrow.left"),
        Right => glyph("→", "the right arrow key", "arrow.right"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_controller_is_known_by_its_category_its_name_or_its_number() {
        for (category, name, kind) in [
            (
                "DualSense",
                "DualSense Wireless Controller",
                Kind::DualSense,
            ),
            ("DualShock 4", "Wireless Controller", Kind::DualShock4),
            ("Xbox One", "Xbox Wireless Controller", Kind::Xbox),
            ("Switch Pro Controller", "Pro Controller", Kind::SwitchPro),
            (
                "Nintendo Switch Joy-Con (L)",
                "Joy-Con (L)",
                Kind::JoyConLeft,
            ),
            (
                "Nintendo Switch Joy-Con (R)",
                "Joy-Con (R)",
                Kind::JoyConRight,
            ),
            (
                "Nintendo Switch Joy-Con (L/R)",
                "Joy-Con (L/R)",
                Kind::JoyCons,
            ),
            ("MFi", "SteelSeries Nimbus", Kind::Generic),
            // Only its name says Switch, so its letters are not to be trusted.
            ("HID", "Gamepad for Switch", Kind::Generic),
        ] {
            assert_eq!(Kind::from_category(category, name), kind, "{category}");
        }
        for (vendor, product, name, nintendo, kind) in [
            (
                0x054c,
                0x0268,
                "PLAYSTATION(R)3 Controller",
                false,
                Kind::DualShock3,
            ),
            (0x057e, 0x2069, "", false, Kind::Switch2Pro),
            (0x057e, 0x2073, "", false, Kind::GameCube),
            (0x045e, 0x028e, "GamePad-1", false, Kind::Xbox360),
            (0x28de, 0x1142, "", false, Kind::Steam),
            (0x0f0d, 0x00c1, "HORIPAD S", true, Kind::SwitchPro),
            (
                0x2dc8,
                0x301b,
                "8BitDo Ultimate 2C Wireless",
                false,
                Kind::Generic,
            ),
        ] {
            assert_eq!(Kind::from_device(vendor, product, name, nintendo), kind);
        }
    }

    #[test]
    fn every_family_names_the_button_under_the_thumb() {
        let bottom = |kind: Kind| kind.glyph(Control::South).unwrap().label;
        assert_eq!(bottom(Kind::Xbox), "A");
        assert_eq!(bottom(Kind::DualSense), "✕");
        assert_eq!(bottom(Kind::SwitchPro), "B");
        assert_eq!(bottom(Kind::Switch2Pro), "B");
        assert_eq!(bottom(Kind::Generic), "↓");
        assert_eq!(bottom(Kind::JoyConLeft), "↓");
        assert_eq!(bottom(Kind::KeyboardMouse), "Space");
        // Yes is the button marked A, or the cross, wherever it is.
        for (kind, label) in [
            (Kind::Xbox, "A"),
            (Kind::DualShock4, "✕"),
            (Kind::SwitchPro, "A"),
            (Kind::JoyCons2, "A"),
        ] {
            assert_eq!(kind.glyph(kind.confirm()).unwrap().label, label);
            assert_ne!(kind.confirm(), kind.cancel());
        }
        let label = |kind: Kind, control| kind.glyph(control).map(|g| g.label);
        assert_eq!(label(Kind::DualSense, Control::View), Some("Create"));
        assert_eq!(label(Kind::DualShock4, Control::View), Some("Share"));
        assert_eq!(label(Kind::DualShock3, Control::View), Some("Select"));
        assert_eq!(label(Kind::Xbox360, Control::Menu), Some("Start"));
        assert_eq!(label(Kind::SwitchPro, Control::RightTrigger), Some("ZR"));
        // One Joy-Con has one of the two small buttons, and rails for shoulders.
        assert_eq!(label(Kind::JoyConLeft, Control::Menu), Some("−"));
        assert_eq!(label(Kind::JoyConLeft, Control::View), None);
        assert_eq!(label(Kind::JoyConRight, Control::Menu), Some("+"));
        assert_eq!(label(Kind::JoyConRight, Control::LeftShoulder), Some("SL"));
    }

    #[test]
    fn whole_controllers_have_every_glyph_and_no_label_twice() {
        for kind in [
            Kind::Xbox,
            Kind::Xbox360,
            Kind::DualSense,
            Kind::DualShock4,
            Kind::DualShock3,
            Kind::SwitchPro,
            Kind::Switch2Pro,
            Kind::JoyCons,
            Kind::JoyCons2,
            Kind::Steam,
            Kind::KeyboardMouse,
        ] {
            let mut labels: Vec<_> = Control::ALL
                .iter()
                .map(|&c| {
                    kind.glyph(c)
                        .unwrap_or_else(|| panic!("{kind:?} {c:?}"))
                        .label
                })
                .collect();
            labels.sort_unstable();
            labels.dedup();
            assert_eq!(labels.len(), Control::ALL.len(), "{kind:?}");
        }
    }
}
