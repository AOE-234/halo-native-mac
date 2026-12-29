//! macOS gives a program the class of a background app from the moment it is an app until its window is in front: slow cores
//! and slow disk, so a match from the lobby loaded up to twice as long. Mach's `task_policy_set` lets a program say
//! itself what it is (`mach/task_policy.h`: `TASK_FOREGROUND_APPLICATION`). macOS may change its mind while the window
//! opens, so it is said again until the window is there. From then on macOS decides alone.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    time::Duration,
};

const CATEGORY: u32 = 1;
const FOREGROUND: i32 = 1;

unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_policy_set(task: u32, flavor: u32, info: *mut i32, count: u32) -> i32;
    fn task_policy_get(
        task: u32,
        flavor: u32,
        info: *mut i32,
        count: *mut u32,
        get_default: *mut u32,
    ) -> i32;
}

fn role() -> i32 {
    let (mut role, mut count, mut default) = (0, 1, 0);
    // SAFETY: the header's signature: this program itself, and room for one number.
    unsafe {
        task_policy_get(
            mach_task_self_,
            CATEGORY,
            &mut role,
            &mut count,
            &mut default,
        )
    };
    role
}
fn be_in_front() {
    if role() != FOREGROUND {
        let mut role = FOREGROUND;
        // SAFETY: as above. If macOS refuses, the match loads as slowly as before.
        unsafe { task_policy_set(mach_task_self_, CATEGORY, &mut role, 1) };
    }
}

/// While this is there, the match counts as the app in front.
pub struct InFront(Arc<AtomicBool>);
impl InFront {
    pub fn begin() -> Self {
        let on = Arc::new(AtomicBool::new(true));
        let theirs = on.clone();
        be_in_front();
        std::thread::spawn(move || {
            while theirs.load(Relaxed) {
                be_in_front();
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Self(on)
    }
}
impl Drop for InFront {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

#[cfg(test)]
#[test]
fn a_match_that_opens_is_no_background_app() {
    /// `PRIO_DARWIN_ROLE` and the class of background apps, as `checks` read them from outside.
    const ROLE: i32 = 6;
    const BACKGROUND: i32 = 6;
    // SAFETY: only numbers. The class is this program's own.
    let put_back = || unsafe { libc::setpriority(ROLE, 0, BACKGROUND) };
    // SAFETY: as above.
    let class = || unsafe { libc::getpriority(ROLE, 0) };
    assert_eq!(put_back(), 0);
    assert_eq!(class(), BACKGROUND);
    let front = InFront::begin();
    assert_ne!(class(), BACKGROUND);
    // macOS says it again while the window opens.
    put_back();
    std::thread::sleep(Duration::from_millis(200));
    assert_ne!(class(), BACKGROUND);
    drop(front);
    std::thread::sleep(Duration::from_millis(60));
    put_back();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(class(), BACKGROUND, "macOS decides again");
    // SAFETY: as above.
    unsafe { libc::setpriority(ROLE, 0, 0) };
}
