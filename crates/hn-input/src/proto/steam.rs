//! Valve's first Steam Controller: by cable, through its wireless receiver, or over Bluetooth. Until told otherwise it
//! types keys and moves the mouse. The right pad is the right stick, and the left pad, clicked, is the direction pad.
use super::*;
use crate::button;

pub const VENDOR: u16 = 0x28de;
pub const WIRED: u16 = 0x1102;
pub const RECEIVER: u16 = 0x1142;
pub const BLUETOOTH: u16 = 0x1106;
/// The page of the interface that is not the keyboard or mouse.
pub const PAGE: u16 = 0xff00;
const COMMAND: usize = 64;
/// Over Bluetooth everything comes in pieces: the report's number, a header, and 18 bytes.
const PIECE: usize = 18;
const PIECE_REPORT: u8 = 3;
const IS_PIECE: u8 = 0x80;
const IS_LAST: u8 = 0x40;

const CLEAR_MAPPINGS: u8 = 0x81;
const DEFAULT_MAPPINGS: u8 = 0x85;
const SETTINGS: u8 = 0x87;
const DEFAULT_SETTINGS: u8 = 0x8e;
const ASK_WIRELESS: u8 = 0xb4;

const PAD_UP: u32 = 1 << 8;
const PAD_RIGHT: u32 = 1 << 9;
const PAD_LEFT: u32 = 1 << 10;
const PAD_DOWN: u32 = 1 << 11;
const PAD_CLICK: u32 = 1 << 17;
const LEFT_TOUCH: u32 = 1 << 19;
const RIGHT_TOUCH: u32 = 1 << 20;
const STICK_CLICK: u32 = 1 << 22;
/// The left pad is touched and the stick moved: reports take turns.
const BOTH: u32 = 1 << 23;

#[derive(Default)]
pub struct Steam {
    product: u16,
    bits: u32,
    stick: [i16; 2],
    right: [i16; 2],
    pulls: [u8; 2],
    pieces: Vec<u8>,
    heard: bool,
}

fn command(what: u8, settings: &[(u8, u16)]) -> Vec<u8> {
    let mut c = vec![what, settings.len() as u8 * 3];
    for (setting, value) in settings {
        c.push(*setting);
        c.extend(value.to_le_bytes());
    }
    c
}

impl Steam {
    pub fn new(product: u16) -> Self {
        Self {
            product,
            ..Self::default()
        }
    }
    /// A command as feature reports.
    fn say(&self, command: &[u8], out: &mut Out) {
        if self.product == BLUETOOTH {
            let last = command.chunks(PIECE).count() - 1;
            for (i, piece) in command.chunks(PIECE).enumerate() {
                let mut r = vec![0; 2 + PIECE];
                r[0] = PIECE_REPORT;
                r[1] = IS_PIECE | i as u8 | if i == last { IS_LAST } else { 0 };
                r[2..2 + piece.len()].copy_from_slice(piece);
                out.send.push(Send::Feature(r));
            }
        } else {
            let mut r = vec![0; 1 + COMMAND];
            r[1..1 + command.len()].copy_from_slice(command);
            out.send.push(Send::Feature(r));
        }
    }
    fn play(&self, out: &mut Out) {
        self.say(&command(CLEAR_MAPPINGS, &[]), out);
        // Report every change, both pads as plain pads, no smoothing.
        self.say(&command(SETTINGS, &[(49, 2), (7, 7), (8, 7), (24, 0)]), out);
    }

    fn pad(&self) -> RawPad {
        const MAP: [(u32, u16); 11] = [
            (1 << 2, button::RIGHT_SHOULDER),
            (1 << 3, button::LEFT_SHOULDER),
            (1 << 4, button::Y),
            (1 << 5, button::B),
            (1 << 6, button::X),
            (1 << 7, button::A),
            (1 << 12, button::BACK),
            (1 << 13, button::GUIDE),
            (1 << 14, button::START),
            (1 << 18, button::RIGHT_THUMB),
            (STICK_CLICK, button::LEFT_THUMB),
        ];
        const PAD: [(u32, u16); 4] = [
            (PAD_UP, button::UP),
            (PAD_DOWN, button::DOWN),
            (PAD_LEFT, button::LEFT),
            (PAD_RIGHT, button::RIGHT),
        ];
        let mut buttons = mapped(self.bits, &MAP);
        if self.bits & PAD_CLICK != 0 {
            buttons |= mapped(self.bits, &PAD);
        }
        let touched = self.bits & RIGHT_TOUCH != 0;
        RawPad {
            buttons,
            left: self.stick.map(axis),
            right: if touched {
                self.right.map(axis)
            } else {
                [0.; 2]
            },
            left_trigger: f32::from(self.pulls[0]) / 255.,
            right_trigger: f32::from(self.pulls[1]) / 255.,
        }
    }
    fn state(&mut self, r: &[u8]) {
        let mut bits = u32_at(r, 8) & 0xff_ffff;
        let at = [i16_at(r, 16), i16_at(r, 18)];
        if bits & LEFT_TOUCH == 0 {
            self.stick = at;
        } else if bits & BOTH == 0 {
            self.stick = [0; 2];
        }
        // Older firmware reports a click of the stick as one of the pad.
        if bits & PAD_CLICK != 0 && bits & (LEFT_TOUCH | BOTH) == 0 {
            bits = bits & !PAD_CLICK | STICK_CLICK;
        }
        self.bits = bits;
        self.pulls = [r[11], r[12]];
        self.right = [i16_at(r, 20), i16_at(r, 22)];
    }
    /// Puts a packet together. True when it was a whole state.
    fn piece(&mut self, r: &[u8]) -> bool {
        if r.len() < 2 + PIECE || r[0] != PIECE_REPORT || r[1] & IS_PIECE == 0 {
            return false;
        }
        let number = usize::from(r[1] & 7);
        if number * PIECE != self.pieces.len() {
            self.pieces.clear();
            if number != 0 {
                return false; // one was lost
            }
        }
        self.pieces.extend(&r[2..2 + PIECE]);
        if r[1] & IS_LAST == 0 {
            if number == 7 {
                self.pieces.clear();
            }
            return false;
        }
        let packet = std::mem::take(&mut self.pieces);
        packet[0] & 0x0f == 4 && self.parts(&packet).is_some()
    }
    /// A state over Bluetooth has only the parts that changed.
    fn parts(&mut self, p: &[u8]) -> Option<()> {
        let there = u16_at(p, 0) & 0xfff0;
        let mut rest = &p[2..];
        let mut part = |bit: u16, len: usize| {
            if there & bit == 0 {
                return Some(None);
            }
            let (data, after) = rest.split_at_checked(len)?;
            rest = after;
            Some(Some(data))
        };
        // All of it must be there before any of it counts.
        let (bits, pulls, _, stick, _, right) = (
            part(0x10, 3)?,
            part(0x20, 2)?,
            part(0x40, 3)?,
            part(0x80, 4)?,
            part(0x100, 4)?,
            part(0x200, 4)?,
        );
        if let Some(b) = bits {
            self.bits = u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16;
        }
        if let Some(p) = pulls {
            self.pulls = [p[0], p[1]];
        }
        if let Some(s) = stick {
            self.stick = [i16_at(s, 0), i16_at(s, 2)];
        }
        if let Some(r) = right {
            self.right = [i16_at(r, 0), i16_at(r, 2)];
        }
        Some(())
    }
}

impl Driver for Steam {
    fn start(&mut self, _: Duration, out: &mut Out) {
        if self.product == RECEIVER {
            self.say(&command(ASK_WIRELESS, &[]), out);
        } else {
            self.play(out);
        }
    }
    fn report(&mut self, _: Duration, r: &[u8], out: &mut Out) {
        let read = if self.product == BLUETOOTH {
            self.piece(r)
        } else if r.len() < 24 || r[..2] != [1, 0] {
            false
        } else {
            match (r[2], r[4]) {
                (1, _) => {
                    self.state(r);
                    true
                }
                (3, 2) => {
                    self.play(out);
                    false
                }
                (3, 1) => {
                    *self = Self::new(self.product);
                    out.gone = true;
                    false
                }
                _ => false,
            }
        };
        if read {
            if !self.heard && self.product == RECEIVER {
                // It was there before we asked.
                self.play(out);
            }
            self.heard = true;
            out.pad = Some(self.pad());
        }
    }
    fn stop(&mut self, out: &mut Out) {
        self.say(&command(DEFAULT_MAPPINGS, &[]), out);
        self.say(&command(DEFAULT_SETTINGS, &[]), out);
        self.say(&command(SETTINGS, &[(8, 0)]), out);
    }
    fn kind(&self) -> Kind {
        Kind::Steam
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

/// Whether the name macOS gives a device's user ("pid 123, steam_osx") is Steam's, which then drives it itself.
pub fn is_steam(creator: &str) -> bool {
    creator
        .rsplit_once(',')
        .is_some_and(|(_, name)| name.trim() == "steam_osx")
}
/// Whether Steam told this program to leave a controller alone: `SDL_GAMECONTROLLER_IGNORE_DEVICES`, a list like
/// "0x28de/0x1102,0x045e/0x028e".
pub fn is_listed(list: &str, vendor: u16, product: u16) -> bool {
    let number = |s: &str| u16::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    list.split(',')
        .filter_map(|e| e.split_once('/'))
        .any(|(v, p)| (number(v), number(p)) == (Some(vendor), Some(product)))
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    fn report(bits: u32, stick: [i16; 2], right: [i16; 2]) -> Vec<u8> {
        let mut r = vec![0; 64];
        (r[0], r[2], r[3]) = (1, 1, 60);
        r[8..11].copy_from_slice(&bits.to_le_bytes()[..3]);
        for (at, v) in [
            (16, stick[0]),
            (18, stick[1]),
            (20, right[0]),
            (22, right[1]),
        ] {
            r[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        r
    }

    #[test]
    fn it_stops_being_a_mouse_and_becomes_one_again() {
        let (mut pad, mut out) = (Steam::new(WIRED), Out::default());
        pad.start(ms(0), &mut out);
        let [Send::Feature(clear), Send::Feature(set)] = &out.send[..] else {
            panic!()
        };
        assert_eq!((clear.len(), &clear[..3]), (65, &[0, 0x81, 0][..]));
        assert_eq!(set[1..15], [0x87, 12, 49, 2, 0, 7, 7, 0, 8, 7, 0, 24, 0, 0]);
        let mut out = Out::default();
        pad.stop(&mut out);
        assert_eq!(out.send.len(), 3);
    }

    #[test]
    fn a_state_by_cable() {
        let mut pad = Steam::new(WIRED);
        let mut read = |bits, stick, right| {
            feed(&mut pad, ms(0), &report(bits, stick, right))
                .pad
                .unwrap()
        };
        use button::*;
        for (bit, expect) in [
            (2, RIGHT_SHOULDER),
            (3, LEFT_SHOULDER),
            (4, Y),
            (5, B),
            (6, X),
            (7, A),
            (12, BACK),
            (13, GUIDE),
            (14, START),
            (15, 0),
            (18, RIGHT_THUMB),
            (22, LEFT_THUMB),
        ] {
            assert_eq!(read(1 << bit, [0; 2], [0; 2]).buttons, expect);
        }
        assert_eq!(read(0, [32767, -32768], [9999; 2]).left, [1., -1.]);
        // The right pad counts only under a thumb.
        assert_eq!(read(0, [0; 2], [32767; 2]).right, [0., 0.]);
        assert_eq!(read(RIGHT_TOUCH, [0; 2], [32767; 2]).right, [1., 1.]);
        // The left pad's place is not the stick's. Taking turns, the stick keeps its last one.
        read(BOTH, [32767, 0], [0; 2]);
        let both = read(BOTH | LEFT_TOUCH | PAD_CLICK | PAD_UP, [5, 5], [0; 2]);
        assert_eq!((both.left, both.buttons), ([1., 0.], UP));
        assert_eq!(read(LEFT_TOUCH | PAD_UP, [5, 5], [0; 2]), RawPad::default());
        assert_eq!(read(PAD_CLICK, [0; 2], [0; 2]).buttons, LEFT_THUMB);
        let mut r = report(0, [0; 2], [0; 2]);
        (r[11], r[12]) = (255, 51);
        let got = feed(&mut pad, ms(0), &r).pad.unwrap();
        assert_eq!((got.left_trigger, got.right_trigger), (1., 0.2));
        survives_anything(&[1, 0, 1], Steam::new(WIRED));
        survives_anything(
            &[PIECE_REPORT, IS_PIECE | IS_LAST, 4],
            Steam::new(BLUETOOTH),
        );
    }

    #[test]
    fn a_receiver_announces_who_comes_and_goes() {
        let (mut pad, mut out) = (Steam::new(RECEIVER), Out::default());
        pad.start(ms(0), &mut out);
        assert!(matches!(&out.send[..], [Send::Feature(f)] if f[1] == ASK_WIRELESS));
        let event = |what| {
            let mut r = vec![0; 64];
            (r[0], r[2], r[4]) = (1, 3, what);
            r
        };
        assert_eq!(feed(&mut pad, ms(1), &event(2)).send.len(), 2);
        assert!(!pad.heard());
        feed(&mut pad, ms(2), &report(0, [0; 2], [0; 2]));
        assert!(pad.heard());
        assert!(feed(&mut pad, ms(3), &event(1)).gone && !pad.heard());
    }

    #[test]
    fn bluetooth_comes_in_pieces() {
        let mut pad = Steam::new(BLUETOOTH);
        let piece = |head: u8, data: &[u8]| {
            let mut r = vec![0; 20];
            (r[0], r[1]) = (3, head);
            r[2..2 + data.len()].copy_from_slice(data);
            r
        };
        // Buttons and stick, in one piece.
        let got = feed(
            &mut pad,
            ms(0),
            &piece(0xc0, &[0x94, 0, 0x80, 0, 0, 0xff, 0x7f, 0, 0]),
        )
        .pad
        .unwrap();
        assert_eq!((got.buttons, got.left), (button::A, [1., 0.]));
        // Only the triggers: the rest stays.
        let got = feed(&mut pad, ms(0), &piece(0xc0, &[0x24, 0, 255, 0]))
            .pad
            .unwrap();
        assert_eq!((got.buttons, got.left_trigger), (button::A, 1.));
        // Two pieces, and one whose beginning was lost.
        assert!(
            feed(&mut pad, ms(0), &piece(0x80, &[0x14, 0, 0]))
                .pad
                .is_none()
        );
        assert_eq!(
            feed(&mut pad, ms(0), &piece(0xc1, &[]))
                .pad
                .unwrap()
                .buttons,
            0
        );
        assert!(
            feed(&mut pad, ms(0), &piece(0xc1, &[0x14, 0, 0x80]))
                .pad
                .is_none()
        );
        assert!(feed(&mut pad, ms(0), &piece(0xc0, &[5, 0])).pad.is_none());
        let mut out = Out::default();
        pad.start(ms(0), &mut out);
        assert!(
            out.send
                .iter()
                .all(|s| matches!(s, Send::Feature(f) if f.len() == 20 && f[..2] == [3, 0xc0]))
        );
    }

    #[test]
    fn steam_comes_first() {
        assert!(
            is_steam("pid 812, steam_osx") && !is_steam("pid 1, WindowServer") && !is_steam("")
        );
        let list = "0x28de/0x1102,0x045e/0x028e";
        assert!(is_listed(list, 0x28de, 0x1102) && is_listed(list, 0x45e, 0x28e));
        assert!(!is_listed(list, 0x28de, 0x1142) && !is_listed("@file", 0, 0));
    }
}
