//! Rumble for controllers that Apple's framework reads but does not shake, or not well: their own output reports. Their
//! buttons keep coming from the framework.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    DualShock4,
    SwitchPro,
    /// 8BitDo Ultimate 2 Wireless.
    EightBitDo,
    Stadia,
    Luna,
}
impl Route {
    pub fn of(vendor: u16, product: u16) -> Option<Self> {
        Some(match (vendor, product) {
            (0x054c, 0x05c4 | 0x09cc | 0x0ba0) => Self::DualShock4,
            (0x057e, 0x2009) => Self::SwitchPro,
            (0x2dc8, 0x6012) => Self::EightBitDo,
            (0x18d1, 0x9400) => Self::Stadia,
            (0x0171, 0x0419) => Self::Luna,
            _ => return None,
        })
    }
    /// Whether this is the controller the framework calls so. `haptics`: it has motors as far as the framework knows.
    pub fn is(self, category: &str, name: &str, haptics: bool) -> bool {
        match self {
            Self::DualShock4 => category == "DualShock 4",
            Self::SwitchPro => category == "Switch Pro Controller",
            Self::EightBitDo => !haptics && name.contains("8BitDo"),
            Self::Stadia => !haptics && name.contains("Stadia"),
            Self::Luna => !haptics && name.contains("Luna"),
        }
    }
    /// Whether a controller of that name can be shaken by its own reports.
    pub fn any(category: &str, name: &str, haptics: bool) -> bool {
        [
            Self::DualShock4,
            Self::SwitchPro,
            Self::EightBitDo,
            Self::Stadia,
            Self::Luna,
        ]
        .iter()
        .any(|r| r.is(category, name, haptics))
    }
    /// After how long an unchanged strength has to be sent again.
    pub fn keep(self) -> Duration {
        Duration::from_millis(match self {
            Self::SwitchPro => 40,
            Self::EightBitDo => 50,
            _ => 1000,
        })
    }
    pub fn packet(self, bluetooth: bool, counter: u8, motors: Motors) -> Vec<u8> {
        let byte = |v| scaled(v, 255);
        match self {
            Self::DualShock4 if bluetooth => {
                // Only the motors are marked as valid, so the light stays as it is.
                let mut r = vec![0; 78];
                (r[0], r[1], r[3]) = (0x11, 0xc4, 0x01);
                (r[6], r[7]) = (byte(motors.high), byte(motors.low));
                let sum = crc32(&r[..74]);
                r[74..].copy_from_slice(&sum.to_le_bytes());
                r
            }
            Self::DualShock4 => {
                let mut r = vec![0; 32];
                (r[0], r[1]) = (0x05, 0x01);
                (r[4], r[5]) = (byte(motors.high), byte(motors.low));
                r
            }
            Self::SwitchPro => switch1::rumble(counter, motors, if bluetooth { 49 } else { 64 }),
            Self::EightBitDo => vec![0x05, byte(motors.low), byte(motors.high), 0, 0],
            Self::Stadia => {
                let mut r = vec![0x05];
                r.extend(motors.low.to_le_bytes());
                r.extend(motors.high.to_le_bytes());
                r
            }
            Self::Luna => {
                vec![
                    0x03,
                    0x0f,
                    0,
                    0,
                    scaled(motors.low, 100),
                    scaled(motors.high, 100),
                    0xff,
                    0,
                    0xeb,
                ]
            }
        }
    }
}

/// Sony's check of a Bluetooth report, which counts the Bluetooth header 0xa2 as well.
fn crc32(data: &[u8]) -> u32 {
    let step = |mut c: u32, b: &u8| {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = c >> 1 ^ (0xedb8_8320 & (c & 1).wrapping_neg());
        }
        c
    };
    !data.iter().fold(step(!0, &0xa2), step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_has_its_own_packet() {
        let m = Motors {
            low: 65535,
            high: 0x8000,
        };
        let bt = Route::DualShock4.packet(true, 0, m);
        assert_eq!(
            (bt.len(), &bt[..8]),
            (78, &[0x11, 0xc4, 0, 1, 0, 0, 128, 255][..])
        );
        assert_eq!(bt[74..], crc32(&bt[..74]).to_le_bytes());
        assert_eq!(
            Route::DualShock4.packet(false, 0, m)[..6],
            [5, 1, 0, 0, 128, 255]
        );
        assert_eq!(Route::EightBitDo.packet(true, 0, m), [5, 255, 128, 0, 0]);
        assert_eq!(Route::Stadia.packet(true, 0, m), [5, 0xff, 0xff, 0, 0x80]);
        assert_eq!(Route::Luna.packet(true, 0, m)[4..6], [100, 51]);
        assert_eq!(Route::SwitchPro.packet(false, 17, m)[..2], [0x10, 1]);
    }

    #[test]
    fn the_checksum_is_the_common_one() {
        // CRC-32 of the bytes a2 31 32 33, worked out bit by bit in the long way.
        let mut c = !0_u32;
        for b in [0xa2_u8, 0x31, 0x32, 0x33] {
            for i in 0..8 {
                let bit = c & 1 ^ u32::from(b >> i & 1);
                c = c >> 1 ^ if bit != 0 { 0xedb8_8320 } else { 0 };
            }
        }
        assert_eq!(crc32(b"123"), !c);
    }

    #[test]
    fn only_controllers_without_motors_of_their_own_are_taken_over_by_name() {
        assert_eq!(Route::of(0x57e, 0x2009), Some(Route::SwitchPro));
        assert_eq!(Route::of(0x45e, 0x0b13), None);
        assert!(Route::DualShock4.is("DualShock 4", "Wireless Controller", true));
        assert!(Route::EightBitDo.is("HID", "8BitDo Ultimate 2", false));
        assert!(!Route::EightBitDo.is("HID", "8BitDo Ultimate 2", true));
    }
}
