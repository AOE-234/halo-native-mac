//! Is it all right to take the screen now? The player's use of the Mac always comes first. From `tools/step0-screen`, with
//! `HIDIdleTime` asked as well.
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_graphics::{
    CGDisplayIsAsleep, CGEventSource, CGEventSourceStateID, CGEventType, CGMainDisplayID,
    CGSessionCopyCurrentDictionary,
};
use std::process::Command;

/// Programs that only keep the screen on, as the player wants it.
const AWAKE: [&str; 2] = ["(stay-awake-dell)", "(caffeinate)"];

/// Seconds since the last key, click, scroll or mouse movement on real hardware.
pub fn idle_seconds() -> f64 {
    // kCGAnyInputEventType is ~0.
    CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::HIDSystemState,
        CGEventType(u32::MAX),
    )
}

fn locked() -> Result<bool, String> {
    let d = CGSessionCopyCurrentDictionary().ok_or("no login session on the screen")?;
    // SAFETY: Apple documents the session dictionary as having string keys and object values.
    let d: &CFDictionary<CFString, CFType> = unsafe { d.cast_unchecked() };
    Ok(
        d.get(&CFString::from_static_str("CGSSessionScreenIsLocked"))
            .and_then(|v| v.downcast::<CFBoolean>().ok())
            .is_some_and(|b| b.as_bool()),
    )
}

fn output(cmd: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if !o.status.success() {
        return Err(format!("{cmd} failed: {}", o.status));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// `HIDIdleTime` in seconds: the same question, answered by the input driver itself. Too slow to ask all the time.
fn hid_idle_seconds() -> Result<f64, String> {
    parse_hid_idle(&output(
        "/usr/sbin/ioreg",
        &["-c", "IOHIDSystem", "-r", "-d", "1", "-k", "HIDIdleTime"],
    )?)
}

fn parse_hid_idle(text: &str) -> Result<f64, String> {
    text.lines()
        .find_map(|l| {
            l.split_once("\"HIDIdleTime\" = ")?
                .1
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map(|ns| ns as f64 / 1e9)
        .ok_or_else(|| "macOS did not tell HIDIdleTime".into())
}

/// `Err` says in words why the screen may not be taken.
pub fn check(need_idle: f64) -> Result<(), String> {
    let idle = idle_seconds().min(hid_idle_seconds()?);
    if idle.is_nan() || idle < need_idle {
        return Err(format!(
            "the player is using the Mac: last input {idle:.1} s ago, {need_idle:.0} s needed"
        ));
    }
    if CGDisplayIsAsleep(CGMainDisplayID()) {
        return Err("the screen is asleep".into());
    }
    if locked()? {
        return Err("the screen is locked".into());
    }
    // A film or a call keeps the screen awake without any input. These helpers always do, so they say nothing.
    for l in output("/usr/bin/pmset", &["-g", "assertions"])?.lines() {
        if l.trim_start().starts_with("pid ")
            && (l.contains("PreventUserIdleDisplaySleep") || l.contains("NoDisplaySleep"))
            && !AWAKE.iter().any(|name| l.contains(name))
        {
            return Err(format!(
                "something keeps the screen awake, perhaps a film or a call: {}",
                l.trim()
            ));
        }
    }
    for p in output("/bin/ps", &["-axo", "comm="])?.lines() {
        let name = p.rsplit('/').next().unwrap_or(p).to_lowercase();
        if [
            "smash",
            "halo couch",
            "halocouch",
            "mcc-",
            "wine",
            "fex",
            "bo2",
            "t6mp",
            "t6zm",
            "cove",
        ]
        .iter()
        .any(|g| name.starts_with(g))
        {
            return Err(format!("a game may be running: {p}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_idle_time_is_nanoseconds_and_never_guessed() {
        let text = "+-o IOHIDSystem  <class IOHIDSystem>\n    {\n      \"HIDIdleTime\" = 402345006250\n    }\n";
        assert_eq!(parse_hid_idle(text), Ok(402.34500625));
        for wrong in [
            "",
            "\"HIDIdleTime\" = ",
            "\"HIDIdleTime\" = -5",
            "\"Other\" = 402345006250",
        ] {
            assert!(parse_hid_idle(wrong).is_err(), "{wrong}");
        }
    }
    #[test]
    fn the_screen_is_refused_when_the_wait_was_not_long_enough() {
        let why = check(f64::INFINITY).unwrap_err();
        assert!(why.contains("the player is using the Mac"), "{why}");
    }
}
