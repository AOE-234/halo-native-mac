//! The screen must not go dark while people play with controllers only: macOS counts the mouse and the keyboard, and nobody
//! touches those. It is told that somebody is there, as if a key had been pressed. No setting changes, and without
//! controllers the screen goes dark as always. For the lobby: a match says it for itself (`play.rs`).
use hn_menu::Device;
use objc2_foundation::NSString;
use std::time::{Duration, Instant};

/// The shortest time a player can set for the screen is a minute.
const AGAIN: Duration = Duration::from_secs(20);

/// Somebody has a hand on it. A stick at rest trembles.
fn is_used(d: &Device) -> bool {
    let p = &d.pad;
    let sticks = [p.left_x, p.left_y, p.right_x, p.right_y];
    p.buttons != 0
        || p.left_trigger.max(p.right_trigger) > 60
        || sticks.iter().any(|v| v.unsigned_abs() > 12_000)
}

#[derive(Default)]
pub struct Awake {
    told: Option<Instant>,
}
impl Awake {
    /// Call it as often as the controllers are looked at. `working`: the app gets ready, which nobody can hurry.
    pub fn look(&mut self, there: &[Device], working: bool) {
        if self.is_time(working || there.iter().any(is_used), Instant::now()) {
            // That is a call into another process, and the lobby draws meanwhile.
            std::thread::spawn(tell);
        }
    }
    fn is_time(&mut self, somebody: bool, now: Instant) -> bool {
        let time = somebody && self.told.is_none_or(|at| now - at >= AGAIN);
        if time {
            self.told = Some(now)
        }
        time
    }
}

fn tell() {
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        /// `IOPMLib.h`. Its first value is a CFString, which an NSString is too.
        fn IOPMAssertionDeclareUserActivity(name: &NSString, kind: u32, id: &mut u32) -> i32;
    }
    /// `kIOPMUserActiveLocal`
    const LOCAL: u32 = 0;
    let name = NSString::from_str("Somebody plays Halo with a controller");
    let mut id = 0;
    // SAFETY: the header's signature. macOS takes it back by itself.
    let refused = unsafe { IOPMAssertionDeclareUserActivity(&name, LOCAL, &mut id) };
    if refused != 0 {
        eprintln!("[app] macOS was not told that somebody plays: {refused:#x}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_on_a_controller_counts_and_a_controller_on_the_table_does_not() {
        let mut d = Device::default();
        assert!(!is_used(&d));
        (d.pad.left_x, d.pad.right_y, d.pad.left_trigger) = (900, -2_000, 20);
        assert!(!is_used(&d));
        d.pad.right_x = i16::MIN;
        assert!(is_used(&d));
        d.pad = Default::default();
        d.pad.buttons = 1;
        assert!(is_used(&d));
    }

    #[test]
    fn macos_is_told_seldom_and_only_while_somebody_is_there() {
        let mut awake = Awake::default();
        let start = Instant::now();
        let mut told = 0;
        for tenth in 0..1200 {
            let now = start + Duration::from_millis(tenth * 100);
            told += u32::from(awake.is_time(tenth < 600, now));
        }
        assert_eq!(told, 3);
    }
}
