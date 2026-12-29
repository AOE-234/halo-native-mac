//! Coming to the front when macOS does not let Halo. A program that is not in front may be refused when it wants to be,
//! for one while a question of macOS is there. What still helps then is that macOS opens Halo's own app once more: it
//! runs already, so that one comes to the front. Only for the lobby: the match is the same app, and macOS could take the
//! wrong one of the two.
use crate::{live, others::Who};
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{NSBundle, NSError, NSURL};
use std::time::{Duration, Instant};

/// The ordinary way has so long to work.
const ORDINARY: f64 = 0.5;
/// How long a second start waits for macOS, twice at most.
const HANDING: Duration = Duration::from_secs(1);

/// Whether the ordinary way has worked.
#[derive(Debug, Default)]
pub struct Forward {
    since: Option<f64>,
}
impl Forward {
    /// Halo has just asked to come to the front, in the ordinary way.
    pub fn asked(&mut self, now: f64) {
        self.since = Some(now)
    }
    /// True once for each time it asked, when it has to be done the other way. For every turn.
    pub fn look(&mut self, who: Who, now: f64) -> bool {
        // It has worked, or there is something in front now that may be a game.
        if matches!(who, Who::Us | Who::PerhapsGame) {
            self.since = None
        }
        let time = self.since.is_some_and(|since| now - since >= ORDINARY);
        if time {
            self.since = None
        }
        time
    }
}

/// By its place, never by its name, and never a second one.
fn how() -> Retained<NSWorkspaceOpenConfiguration> {
    let how = NSWorkspaceOpenConfiguration::configuration();
    how.setActivates(true);
    how.setAddsToRecentItems(false);
    how.setCreatesNewApplicationInstance(false);
    // Another copy of Halo that runs is not this one.
    how.setAllowsRunningApplicationSubstitution(false);
    how
}
/// macOS has to know this very process as the one that runs from there, and no other: else it could start a second one, or
/// bring another one.
fn is_the_only_one(us: i32, from_there: &[i32]) -> bool {
    from_there == [us]
}
/// The app that is running, if it is safe to open it again.
fn ours() -> Option<Retained<NSURL>> {
    let bundle = NSBundle::mainBundle();
    let (place, name) = (bundle.bundleURL(), bundle.bundleIdentifier()?);
    if place.pathExtension()?.to_string() != "app" {
        return None;
    }
    let there = |app: &NSRunningApplication| {
        let its = app.bundleURL().and_then(|url| url.path());
        its.is_some() && its == place.path()
    };
    let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(&name);
    let all = all.iter().filter(|app| there(app));
    let all: Vec<_> = all.map(|app| app.processIdentifier()).collect();
    is_the_only_one(std::process::id() as i32, &all).then_some(place)
}
/// This program was opened although Halo is open already. macOS put it in front for that, and only the app in front can give
/// the front away. Main thread, and never in a test.
pub fn hand_to(other: u32) {
    let (Some(main), Some(other)) = (
        MainThreadMarker::new(),
        NSRunningApplication::runningApplicationWithProcessIdentifier(other as i32),
    ) else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    app.finishLaunching();
    let wait = |done: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !done() && began.elapsed() < HANDING {
            live::events(0.03);
        }
    };
    wait(&|| app.isActive());
    app.yieldActivationToApplication(&other);
    let us = NSRunningApplication::currentApplication();
    let all = NSApplicationActivationOptions::ActivateAllWindows;
    other.activateFromApplication_options(&us, all);
    wait(&|| other.isActive());
}
/// Main thread, and never in a test.
pub fn open_again() {
    let Some(place) = ours() else {
        return eprintln!("[lobby] macOS kept Halo behind, and there is no safe other way");
    };
    let done = RcBlock::new(|_: *mut NSRunningApplication, error: *mut NSError| {
        // SAFETY: null, or an error that lives during this call.
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!("[lobby] macOS did not bring Halo to the front: {error}");
        }
    });
    let desk = NSWorkspace::sharedWorkspace();
    desk.openApplicationAtURL_configuration_completionHandler(&place, &how(), Some(&done));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When it is done the other way, in a minute with this in front after asking.
    fn times(who: Who) -> Vec<f64> {
        let mut forward = Forward::default();
        assert!(!forward.look(who, 0.), "nobody has asked");
        forward.asked(1.);
        let turns = (0..600).map(|n| 1. + f64::from(n) / 10.);
        turns.filter(|now| forward.look(who, *now)).collect()
    }
    #[test]
    fn the_other_way_comes_once_for_each_press_and_only_when_it_is_needed() {
        for who in [Who::App, Who::Settings, Who::Question] {
            let all = times(who);
            assert!(all.len() == 1 && all[0] >= 1. + ORDINARY, "{who:?} {all:?}");
        }
        // It has worked, or a game has come.
        assert!(times(Who::Us).is_empty() && times(Who::PerhapsGame).is_empty());
        let mut forward = Forward::default();
        forward.asked(0.);
        assert!(!forward.look(Who::App, 0.4) && !forward.look(Who::Us, 0.45));
        assert!(!forward.look(Who::App, 9.), "somebody left again");
        forward.asked(10.);
        assert!(forward.look(Who::App, 10.6), "the next press");
    }
    #[test]
    fn never_a_second_halo_and_never_another_one() {
        let how = how();
        assert!(how.activates() && !how.createsNewApplicationInstance());
        assert!(!how.allowsRunningApplicationSubstitution());
        assert!(is_the_only_one(7, &[7]));
        for others in [&[][..], &[8], &[7, 8], &[8, 7]] {
            assert!(!is_the_only_one(7, others), "{others:?}");
        }
        // This test is no app, so there is nothing to open.
        assert!(ours().is_none());
    }
}
