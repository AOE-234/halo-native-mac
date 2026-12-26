//! Wrong use stops with a sentence and exit code 70. Each case runs in a child of its own and is a plain exit.
use hn_abi::{TurnScheduler, services::FiberId};
use hn_turn::{Turns, adopt_thread};
use std::process::Command;

const WHICH: &str = "HN_TEST_STOP";
static TURNS: Turns = Turns::new();

#[test]
fn child() {
    let Ok(which) = std::env::var(WHICH) else {
        return;
    };
    if which != "class" {
        adopt_thread();
    }
    match which.as_str() {
        "class" => TURNS.enter(),
        "twice" => (TURNS.enter(), TURNS.enter()).0,
        "leave" => TURNS.leave(),
        "end" => drop(
            std::thread::spawn(|| {
                adopt_thread();
                TURNS.enter();
            })
            .join(),
        ),
        "switch" => TURNS.switch_to_fiber(FiberId(1)),
        "delete" => TURNS.delete_fiber(FiberId(1)),
        _ => {}
    }
}

#[test]
fn wrong_use_stops_by_name() {
    for (which, words) in [
        ("class", "without macOS class USER_INTERACTIVE"),
        ("twice", "asked for the turn it already has"),
        ("leave", "gave up a turn it does not have"),
        ("end", "ended with the turn in its hands"),
        ("switch", "a fiber switch without the turn"),
        ("delete", "fiber 1 does not exist"),
    ] {
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child", "--nocapture"])
            .env(WHICH, which)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(70), "{which}: {said}");
        assert!(said.contains(words), "{which}: {said}");
    }
}
