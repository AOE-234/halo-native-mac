//! How each controller that macOS leaves to us talks. Everything here is bytes in, bytes out: no device, no clock and no
//! Apple type, so every packet is tested without a controller. [`mac`](crate::mac) moves the bytes.
//!
//! The protocols are the controllers' own. Most of this follows Smash Native's drivers (MIT), which name their sources:
//! dekuNukem's and ndeadly's notes on Nintendo's controllers, SDL, and Linux's xpad, hid-sony, hid-steam, hid-nintendo.
pub mod ds3;
pub mod erm;
pub mod gc_adapter;
pub mod gip;
pub mod hid;
pub mod joycons;
pub mod nintendo;
pub mod steam;
pub mod switch1;
pub mod switch2;
pub mod xusb;

use crate::{Battery, Kind, Motion, Motors, RawPad};
use std::time::Duration;

/// How often a driver that is [`busy`](Driver::busy) wants its [`tick`](Driver::tick).
pub const TICK: Duration = Duration::from_millis(15);

/// Something to write to the controller, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Send {
    /// An output report, its number first (0 for a device without numbers). On USB interfaces: a packet.
    Report(Vec<u8>),
    /// The same, but only the newest one waits: rumble that comes late is worth nothing.
    Newest(Vec<u8>),
    /// A feature report, its number first.
    Feature(Vec<u8>),
    /// Asks for a feature report. Its content does not matter.
    Get { id: u8, len: usize },
    /// For a controller with a separate way for commands. `console`: on the channel the Switch 2 itself uses.
    Command { bytes: Vec<u8>, console: bool },
    /// Switch 2 over Bluetooth: have the input reports sent. `side`: those of a Joy-Con's own kind.
    Listen { side: bool },
}

/// One Joy-Con, which plays alone or as half of a pair ([`joycons`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Half {
    pub right: bool,
    /// [`nintendo`] bits.
    pub buttons: u32,
    /// As the Joy-Con is held upright.
    pub stick: [f32; 2],
    /// See [`DeviceInfo::rest`](crate::DeviceInfo::rest).
    pub rest: f32,
    /// Upright too.
    pub motion: Option<Motion>,
}

/// What a driver has to say.
#[derive(Debug, Default)]
pub struct Out {
    pub send: Vec<Send>,
    pub pad: Option<RawPad>,
    pub half: Option<Half>,
    pub motion: Option<Motion>,
    pub battery: Option<Battery>,
    /// The controller left, or never answered: as if unplugged. A receiver's next controller may come by the same way.
    pub gone: bool,
}

/// One controller on one connection. `now` is a clock that only goes forward.
pub trait Driver {
    fn start(&mut self, _now: Duration, _out: &mut Out) {}
    /// What came from the controller: a report with its number first, or a USB packet.
    fn report(&mut self, now: Duration, data: &[u8], out: &mut Out);
    /// An answer on the separate way for commands.
    fn answer(&mut self, _now: Duration, _data: &[u8], _out: &mut Out) {}
    /// At least four times a second; every [`TICK`] while busy.
    fn tick(&mut self, _now: Duration, _out: &mut Out) {}
    fn busy(&self) -> bool {
        false
    }
    /// Its player, for the lights. `None` while it waits for a place.
    fn seat(&mut self, _player: Option<usize>, _out: &mut Out) {}
    /// What its motors should do from now on; sent with the next tick.
    fn rumble(&mut self, _motors: Motors) {}
    /// Leaves the controller silent and as it was found.
    fn stop(&mut self, _out: &mut Out) {}
    fn kind(&self) -> Kind;
    fn can_rumble(&self) -> bool {
        true
    }
    /// See [`DeviceInfo::rest`](crate::DeviceInfo::rest).
    fn rest(&self) -> [f32; 2] {
        [0.; 2]
    }
    /// The address or serial number it told us.
    fn id(&self) -> Option<String> {
        None
    }
    /// Whether a report ever came.
    fn heard(&self) -> bool;
}

/// Decides when a rumble report is due. A change goes out with the next tick, a pulse that began and ended between two
/// ticks is played once, a buzz that goes on is repeated so that a lost report or a time limit in the controller does
/// not end it, and silence is sent three times.
#[derive(Clone, Debug, Default)]
pub struct Buzz {
    want: Motors,
    peak: Motors,
    last: Option<(Duration, Motors)>,
    silences: u8,
}
impl Buzz {
    pub fn set(&mut self, motors: Motors) {
        self.want = motors;
        self.peak = Motors {
            low: self.peak.low.max(motors.low),
            high: self.peak.high.max(motors.high),
        };
    }
    /// Says so even if nothing has rumbled here. A program before this one may have ended in the middle of a rumble, and
    /// not every controller stops by itself.
    pub fn quiet(&mut self) {
        self.silences = self.silences.max(1);
    }
    pub fn busy(&self) -> bool {
        self.peak != Motors::default() || self.want != Motors::default() || self.silences > 0
    }
    /// What to send now, if anything. `keep`: after how long an unchanged strength is sent again.
    pub fn due(&mut self, now: Duration, keep: Duration) -> Option<Motors> {
        let since = self
            .last
            .map_or(Duration::MAX, |(at, _)| now.saturating_sub(at));
        if !self.busy() || since < TICK * 4 / 5 {
            return None;
        }
        let motors = self.peak;
        if motors == Motors::default() {
            self.silences -= 1;
        } else if self.last.is_some_and(|(_, m)| m == motors) && since < keep {
            self.peak = self.want;
            return None;
        } else {
            self.silences = 3;
        }
        self.peak = self.want;
        self.last = Some((now, motors));
        Some(motors)
    }
}

/// 0 to 65535 as 0 to 1.
pub fn share(motor: u16) -> f32 {
    f32::from(motor) / 65535.
}
/// 0 to 65535 as 0 to `full`. The weakest buzz is not rounded to none.
pub fn scaled(motor: u16, full: u8) -> u8 {
    ((u32::from(motor) * u32::from(full)).div_ceil(65535)) as u8
}

pub fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}
pub fn i16_at(data: &[u8], at: usize) -> i16 {
    u16_at(data, at) as i16
}
pub fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}
/// A signed axis as -1 to 1.
pub fn axis(value: i16) -> f32 {
    f32::from(value).max(-32767.) / 32767.
}
/// Two 12-bit numbers in three bytes, as Nintendo packs its sticks.
pub fn pair12(data: &[u8]) -> [u16; 2] {
    let (a, b, c) = (u16::from(data[0]), u16::from(data[1]), u16::from(data[2]));
    [a | (b & 0x0f) << 8, b >> 4 | c << 4]
}
/// Turns bits into other bits.
pub fn mapped(bits: u32, map: &[(u32, u16)]) -> u16 {
    map.iter()
        .filter(|(from, _)| bits & from != 0)
        .fold(0, |all, (_, to)| all | to)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    pub fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    /// Feeds one report and returns everything that came of it.
    pub fn feed(driver: &mut impl Driver, now: Duration, data: &[u8]) -> Out {
        let mut out = Out::default();
        driver.report(now, data, &mut out);
        out
    }
    pub fn ticked(driver: &mut impl Driver, now: Duration) -> Vec<Send> {
        let mut out = Out::default();
        driver.tick(now, &mut out);
        out.send
    }
    /// No driver may stumble over any input: every length, filled with every kind of byte. Half of it begins with `head`,
    /// as a real report does, or a driver would throw all of it away and prove nothing (R23-02). What is ready only after
    /// a talk comes here after it.
    pub fn survives_anything(head: &[u8], mut driver: impl Driver) {
        let (mut seed, mut read) = (0x1234_5678_u32, false);
        driver.start(ms(0), &mut Out::default());
        for round in 0..6000_u32 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (seed >> 24) as usize % 80;
            let mut data: Vec<u8> = (0..len as u32)
                .map(|i| match round % 3 {
                    0 => 0xff,
                    1 => 0,
                    _ => (seed.rotate_left(i % 32) >> 7) as u8,
                })
                .collect();
            if let Some(first) = data.first_mut() {
                *first = [0, 1, 2, 3, 5, 7, 8, 9, 0x20, 0x21, 0x30, 0x3f, 0x81]
                    [(seed >> 8) as usize % 13];
            }
            if round % 2 == 0 {
                data.iter_mut().zip(head).for_each(|(to, from)| *to = *from);
            }
            let (now, out) = (ms(u64::from(round) * 7), &mut Out::default());
            driver.report(now, &data, out);
            driver.answer(now, &data, out);
            driver.tick(now, out);
            read |= out.pad.is_some() || out.half.is_some();
            if let Some(pad) = out.pad {
                assert!(pad.left.iter().chain(&pad.right).all(|v| v.is_finite()));
            }
        }
        driver.stop(&mut Out::default());
        assert!(read, "not one report was read");
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::ms, *};

    /// A match that stopped itself has told no controller that the rumble is over. The next program does.
    #[test]
    fn whoever_gets_a_place_is_told_once_to_be_still() {
        let still = Motors::default();
        let mut buzz = Buzz::default();
        buzz.quiet();
        let sent = [0, 20, 40].map(|t| buzz.due(ms(t), ms(1000)));
        assert_eq!((sent, buzz.busy()), ([Some(still), None, None], false));
        // What rumbles now is not held up by it.
        let (mut buzz, on) = (Buzz::default(), Motors { low: 9, high: 0 });
        buzz.quiet();
        buzz.set(on);
        assert_eq!(buzz.due(ms(0), ms(1000)), Some(on));

        let drivers: [(Box<dyn Driver>, Vec<u8>); 2] = [
            (
                Box::new(gip::Gip::new(0, 0)),
                vec![9, 0, 0, 9, 0, 0x0f, 0, 0, 0, 0, 0xff, 0, 0xeb],
            ),
            (Box::new(xusb::Xusb::default()), xusb::rumble(still)),
        ];
        for (mut pad, packet) in drivers {
            let mut out = Out::default();
            pad.seat(Some(0), &mut out);
            for t in [0, 20, 40] {
                pad.tick(ms(t), &mut out);
            }
            out.send.retain(|s| matches!(s, Send::Newest(_)));
            assert_eq!(out.send, [Send::Newest(packet)], "{:?}", pad.kind());
        }
        let mut out = Out::default();
        ds3::Ds3::default().seat(Some(0), &mut out);
        assert_eq!(out.send, [Send::Report(ds3::output(Some(0), still))]);
    }

    #[test]
    fn a_short_pulse_is_played_a_long_one_repeated_and_silence_sent_three_times() {
        let mut buzz = Buzz::default();
        let (keep, on) = (ms(40), Motors { low: 9, high: 0 });
        assert_eq!(buzz.due(ms(0), keep), None);
        buzz.set(on);
        buzz.set(Motors::default());
        assert_eq!(buzz.due(ms(1), keep), Some(on));
        assert_eq!(buzz.due(ms(2), keep), None); // too soon for the radio
        for t in [16, 31, 46] {
            assert_eq!(buzz.due(ms(t), keep), Some(Motors::default()));
        }
        assert!(!buzz.busy() && buzz.due(ms(61), keep).is_none());
        buzz.set(on);
        let sent: Vec<_> = (0..8)
            .filter(|t| buzz.due(ms(100 + t * 15), keep).is_some())
            .collect();
        assert_eq!(sent, [0, 3, 6]);
        assert!(buzz.busy());
    }

    #[test]
    fn numbers() {
        assert_eq!(pair12(&[0x34, 0x12, 0xab]), [0x234, 0xab1]);
        assert_eq!([0, 1, 65535].map(|v| scaled(v, 100)), [0, 1, 100]);
        assert_eq!([i16::MIN, 0, i16::MAX].map(axis), [-1., 0., 1.]);
    }
}
