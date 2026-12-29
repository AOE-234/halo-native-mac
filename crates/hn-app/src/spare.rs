//! Whether the Mac has something to spare for a match that nobody has asked for yet: it is on a charger that gives
//! enough, and no program is short of memory.
use crate::ahead::No;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSString, ns_string};
use std::{
    ffi::{c_int, c_long, c_ulong, c_void},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    time::{Duration, Instant},
};

/// How often macOS is asked where its power comes from. A question to another program, so not on the page's thread.
const POWER: Duration = Duration::from_secs(2);

/// macOS has said that memory is short, and has not taken it back.
static SHORT: AtomicBool = AtomicBool::new(false);

pub struct Spare {
    /// `false` until macOS has answered.
    charger: Arc<AtomicBool>,
}
impl Spare {
    pub fn watch() -> Self {
        watch_memory();
        let charger = Arc::new(AtomicBool::new(false));
        let theirs = Arc::downgrade(&charger);
        std::thread::spawn(move || {
            let mut battery = Battery::default();
            while let Some(charger) = theirs.upgrade() {
                let (on, percent) = power();
                charger.store(battery.has_enough(on, percent, Instant::now()), Relaxed);
                drop(charger);
                std::thread::sleep(POWER);
            }
        });
        Self { charger }
    }
    pub fn is_there(&self) -> Result<(), No> {
        if SHORT.load(Relaxed) {
            Err(No::Memory)
        } else if !self.charger.load(Relaxed) {
            Err(No::Battery)
        } else {
            Ok(())
        }
    }
}

/// A weak adapter gives less than the Mac takes. macOS then still says "charging", and only the percentage tells.
#[derive(Default)]
struct Battery {
    percent: Option<i64>,
    fell: Option<Instant>,
}
/// So long after the last percent was lost the battery counts as falling, unless it gains one.
const FALLING: Duration = Duration::from_secs(600);
impl Battery {
    /// `percent`: `None` for a Mac without a battery.
    fn has_enough(&mut self, charger: bool, percent: Option<i64>, now: Instant) -> bool {
        match (self.percent, percent) {
            (Some(before), Some(percent)) if percent < before => self.fell = Some(now),
            (Some(before), Some(percent)) if percent > before => self.fell = None,
            _ => {}
        }
        self.percent = percent;
        charger && self.fell.is_none_or(|at| now - at >= FALLING)
    }
}

/// Whether the Mac is on its charger, and how full its battery is.
fn power() -> (bool, Option<i64>) {
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        // `ps/IOPowerSources.h`. "Get" gives what belongs to the first answer.
        fn IOPSCopyPowerSourcesInfo() -> *mut NSObject;
        fn IOPSGetProvidingPowerSourceType(info: *const NSObject) -> *const NSString;
        fn IOPSCopyPowerSourcesList(info: *const NSObject) -> *mut NSArray<NSObject>;
        fn IOPSGetPowerSourceDescription(
            info: *const NSObject,
            source: *const NSObject,
        ) -> *const NSDictionary<NSString, NSObject>;
    }
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: the headers' signatures. Core Foundation's texts, lists and numbers are Foundation's too. What was
        // copied is ours to let go, which `Retained` does, and it lives until the end of this block.
        unsafe {
            let Some(info) = Retained::from_raw(IOPSCopyPowerSourcesInfo()) else {
                return (false, None);
            };
            let from = IOPSGetProvidingPowerSourceType(&*info).as_ref();
            // `kIOPMACPowerKey`
            let charger = from.is_some_and(|from| from.to_string() == "AC Power");
            let sources = Retained::from_raw(IOPSCopyPowerSourcesList(&*info));
            let first = sources.as_ref().and_then(|all| all.firstObject());
            let about =
                first.and_then(|source| IOPSGetPowerSourceDescription(&*info, &*source).as_ref());
            // `kIOPSCurrentCapacityKey`
            let percent = about
                .and_then(|about| about.objectForKey(ns_string!("Current Capacity")))
                .and_then(|n| n.downcast::<NSNumber>().ok())
                .map(|n| n.as_i64());
            (charger, percent)
        }
    })
}

/// `dispatch/source.h`: "memory pressure", which macOS sends to every program that wants to hear of it.
fn watch_memory() {
    const NORMAL: c_ulong = 1;
    const WARN: c_ulong = 2;
    const CRITICAL: c_ulong = 4;
    unsafe extern "C" {
        static _dispatch_source_type_memorypressure: c_void;
        fn dispatch_get_global_queue(which: c_long, flags: c_ulong) -> *mut c_void;
        fn dispatch_source_create(
            kind: *const c_void,
            handle: usize,
            mask: c_ulong,
            queue: *mut c_void,
        ) -> *mut c_void;
        fn dispatch_source_get_data(source: *mut c_void) -> c_ulong;
        fn dispatch_set_context(source: *mut c_void, context: *mut c_void);
        fn dispatch_source_set_event_handler_f(
            source: *mut c_void,
            handler: extern "C" fn(*mut c_void),
        );
        fn dispatch_resume(source: *mut c_void);
    }
    extern "C" fn told(source: *mut c_void) {
        // SAFETY: the source is its own context, and lives as long as the program.
        let data = unsafe { dispatch_source_get_data(source) };
        SHORT.store(data & (WARN | CRITICAL) != 0, Relaxed);
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // It only tells of changes, so what is so already has to be asked for.
        let (mut level, mut size) = (0 as c_int, size_of::<c_int>());
        // SAFETY: room for one number, as is said.
        let code = unsafe {
            libc::sysctlbyname(
                c"kern.memorystatus_vm_pressure_level".as_ptr(),
                (&raw mut level).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        SHORT.store(code == 0 && level > 1, Relaxed);
        // SAFETY: the header's signatures. The source is never let go.
        unsafe {
            let source = dispatch_source_create(
                &raw const _dispatch_source_type_memorypressure,
                0,
                NORMAL | WARN | CRITICAL,
                dispatch_get_global_queue(0, 0),
            );
            if source.is_null() {
                return;
            }
            dispatch_set_context(source, source);
            dispatch_source_set_event_handler_f(source, told);
            dispatch_resume(source);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_says_where_the_power_comes_from() {
        let words = std::process::Command::new("pmset")
            .args(["-g", "batt"])
            .output()
            .unwrap();
        let words = String::from_utf8_lossy(&words.stdout).into_owned();
        let (charger, percent) = power();
        assert_eq!(charger, words.contains("AC Power"), "{words}");
        if let Some(percent) = percent {
            assert!(
                (0..=100).contains(&percent) && words.contains('%'),
                "{words}"
            );
        }
    }

    #[test]
    fn a_charger_that_gives_too_little_is_none() {
        let (mut battery, began) = (Battery::default(), Instant::now());
        let at = |minutes: u64| began + Duration::from_secs(60 * minutes);
        assert!(battery.has_enough(true, Some(100), at(0)));
        assert!(battery.has_enough(true, Some(100), at(1)));
        // It loses a percent every few minutes, and rests in between.
        for (minute, percent) in [(2, 99), (4, 99), (6, 98), (15, 98)] {
            assert!(
                !battery.has_enough(true, Some(percent), at(minute)),
                "{minute}"
            );
        }
        assert!(
            battery.has_enough(true, Some(98), at(16)),
            "it has not lost any for long"
        );
        assert!(!battery.has_enough(true, Some(97), at(17)));
        assert!(battery.has_enough(true, Some(98), at(18)), "it gains again");
        assert!(!battery.has_enough(false, Some(98), at(19)));
        // A Mac without a battery.
        assert!(Battery::default().has_enough(true, None, at(0)));
    }

    #[test]
    fn nothing_is_spared_while_memory_is_short() {
        let spare = Spare {
            charger: Arc::new(AtomicBool::new(true)),
        };
        watch_memory();
        SHORT.store(true, Relaxed);
        assert_eq!(spare.is_there(), Err(No::Memory));
        SHORT.store(false, Relaxed);
        assert_eq!(spare.is_there(), Ok(()));
        spare.charger.store(false, Relaxed);
        assert_eq!(spare.is_there(), Err(No::Battery));
    }
}
