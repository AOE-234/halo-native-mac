//! `examples/lobby-run.rs`, which `checks/SAVES.zsh` runs, with a match that is only a script: it has to notice what it is
//! there for. cargo builds the examples before these tests, but not with `--test lobby_run` alone.
mod common;
use common::*;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

/// Two matches after each other, PLAY and PLAY AGAIN. The second one runs `second`, in the folder of the saved games.
fn two_matches(name: &str, second: &str) -> (bool, String) {
    let scratch = Scratch::new(name);
    let note = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/old_files/halo3-70.json");
    let script = scratch.0.join("match");
    let text = format!(
        "#!/bin/sh\nset -e\nmkdir -p \"$PRIVATE/Saved games\"; cd \"$PRIVATE/Saved games\"\n\
         if [ \"$3\" = match-0 ]; then printf first > halo3-70.save; cp '{note}' halo3-70.json; exit; fi\n{second}\n"
    );
    fs::write(&script, text).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    // In one of the folders above this test's own; which one depends on the version of cargo.
    let own = std::env::current_exe().unwrap();
    let programs = own
        .ancestors()
        .map(|folder| folder.join("examples/lobby-run"));
    let program = programs
        .into_iter()
        .find(|p| p.is_file())
        .expect("cargo has not built examples/lobby-run.rs");
    let done = Command::new(&program)
        .args(["halo3", "70"])
        .arg(&script)
        .args(["play:45:2", "play:20:1"])
        .env("PRIVATE", scratch.0.join("private"))
        .env("MENU", halo().join("work/build"))
        .env("COLLECTION", collection())
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", program.display()));
    (
        done.status.success(),
        String::from_utf8_lossy(&done.stdout).into_owned(),
    )
}

#[test]
fn a_play_again_that_saved_nothing_of_its_own_shows_nothing() {
    let (good, said) = two_matches("own", "printf second > halo3-70-2.save");
    assert!(good, "{said}");
    // The first one is safe, but nothing was there that could have written over it. That it moved does not count either.
    for (name, second) in [
        ("none", ""),
        (
            "moved",
            "mkdir older; mv halo3-70.save older/halo3-70-1.save",
        ),
    ] {
        let (good, said) = two_matches(name, second);
        assert!(!good, "{said}");
        assert!(said.contains("saved no checkpoint of its own"), "{said}");
    }
}

#[test]
fn a_first_checkpoint_that_is_written_over_is_noticed() {
    let (good, said) = two_matches("lost", "printf second > halo3-70.save");
    assert!(!good, "{said}");
    assert!(said.contains("THE FIRST CHECKPOINT IS LOST"), "{said}");
}
