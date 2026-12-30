//! Whole matches with a made-up engine: every step from the start options to the end.
mod common;
use common::*;
use hn_abi::{
    MccHost,
    services::{MatchOptions, MatchState, PadState, Title},
};
use hn_mcc::{EngineRules, Mcc, ModeRules, NOT_STARTED, SaveResult, Settings, Table};
use std::sync::atomic::Ordering::*;

static RULES: EngineRules = EngineRules {
    title: Title::Halo4,
    folder: "made-up",
    modes: &[
        ModeRules {
            mode: 1,
            fewest: 1,
            most: 4,
            names_campaign: true,
            needs_variant: false,
            leave_ms: 300,
        },
        ModeRules {
            mode: 3,
            fewest: 2,
            most: 4,
            names_campaign: false,
            needs_variant: true,
            leave_ms: 100,
        },
    ],
    editor_kind: 5,
    classic: false,
    second_colours: None,
    campaign_group: 2,
    before_start: |_| (),
};
const FILES: &[(&str, &[u8])] = &[
    ("rules/plain.bin", b"\x02plain rules"),
    ("rules/forge.bin", b"\x05forge rules"),
    ("rules/bad.bin", b"\xFFbroken"),
    ("maps/one.mvar", b"\x51a layout"),
];

fn options(players: u32, variant: &str) -> MatchOptions {
    MatchOptions {
        title: Title::Halo4,
        mode: 3,
        map: 81,
        players,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: Some(variant.into()),
        layout: None,
        seed: Some(4660),
    }
}
fn mcc(scratch: &Scratch) -> Mcc {
    let fonts = scratch.0.join("fonts");
    Mcc::new(PARTS, &RULES, ENGINE, scratch.folders(), fonts)
}
fn ended(mcc: &Mcc) -> (i32, String) {
    until("the end", || {
        matches!(mcc.state(), MatchState::Ended { .. })
    });
    match mcc.state() {
        MatchState::Ended { reason, message } => (reason, message),
        _ => unreachable!(),
    }
}

#[test]
fn a_match_from_start_to_end_and_another_after_it() {
    let _one = alone();
    let s = Scratch::new("match", "made-up", FILES);
    let mcc = mcc(&s);
    assert!(matches!(
        mcc.state(),
        MatchState::Ended {
            reason: NOT_STARTED,
            ..
        }
    ));
    let settings = Settings {
        field_of_view: 90,
        ..Default::default()
    };
    mcc.set_table(Table {
        settings,
        teams: Some(vec![1, 0]),
        names: vec![None, Some("Ali".into())],
    });
    lock(&PADS)[1] = PadState::default();
    for round in 0..2 {
        lock(&CALLS).clear();
        mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).unwrap();
        assert!(
            mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).is_err(),
            "one at a time"
        );
        until("play", || mcc.state() == MatchState::Playing);
        until("pictures", || mcc.frames() > 5);

        let pressed = PadState {
            buttons: 0x1000,
            right_x: 7,
            ..Default::default()
        };
        lock(&PADS)[1] = pressed;
        until("the button", || {
            calls().iter().any(|c| c.contains("[00, 10, 00"))
        });
        mcc.set_paused(true);
        until("the pause", || calls().contains(&"send 0".into()));
        until("hands off", || {
            calls().iter().filter(|c| c.starts_with("pad 2")).count() == 2
        });
        lock(&PADS)[1] = PadState::default();
        mcc.request_exit();
        assert_eq!(ended(&mcc), (0, "bye".into()), "round {round}");
        mcc.set_paused(false);

        let want = [
            "languages en-US en-US en-US",
            "data access",
            "rules, 12 bytes",
            "layout of map [51, 00, 00, 00, 00, 00, 88, 88, 00, 00, 00, 00, 00, 00, 00, 00]",
            "engine",
            "graphics d0 c0 5c 0",
            "start",
            "Player 1 is 9000000000100, view 90",
            "Ali is 9000000000101, view 90",
            r"folder C:\Couch\made-up-3\",
            "guid [00, 00, 00, 00, 00, 00, 34, 12, 80, 00, 00, 00, 00, 00, 00, 01]",
            "send 0",
            "send 1",
            "send 13",
        ];
        // The engine reads the controllers on a thread of its own.
        let (pads, others): (Vec<_>, Vec<_>) =
            calls().into_iter().partition(|c| c.starts_with("pad"));
        assert_eq!(others, want);
        assert_eq!(
            pads,
            [
                "pad 2 [00, 10, 00, 00, 00, 00, 00, 00, 00, 00, 07, 00]",
                "pad 2 [00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00]",
            ]
        );
        assert!(!mcc.needs_restart());
        assert!(s.0.join("private/made-up-3").is_dir());
    }
}

#[test]
fn forge_saves_go_to_the_private_folder_and_load_again() {
    let _one = alone();
    let s = Scratch::new("forge", "made-up", FILES);
    let mcc = mcc(&s);
    mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).unwrap();
    until("play", || mcc.state() == MatchState::Playing);
    assert_eq!(mcc.save_layout(), None, "not Forge");
    mcc.request_exit();
    ended(&mcc);

    mcc.start(&options(4, "rules/forge.bin"), GRAPHICS).unwrap();
    until("play", || mcc.state() == MatchState::Playing);
    assert_eq!(mcc.save_layout(), Some(1));
    let mut result = None;
    until("the save", || {
        result = result.take().or_else(|| mcc.take_save_result());
        result.is_some()
    });
    let Some((1, SaveResult::Saved(name))) = result else {
        panic!("{result:?}")
    };
    mcc.request_exit();
    ended(&mcc);
    assert_eq!(
        std::fs::read(s.0.join("private").join(&name)).unwrap(),
        map_layout(81)
    );

    let mut again = options(2, "rules/forge.bin");
    again.layout = Some(name.clone());
    mcc.start(&again, GRAPHICS).unwrap();
    until("play", || mcc.state() == MatchState::Playing);
    let block = lock(&BLOCKS).last().unwrap().clone();
    assert!(block[0x1d400..].starts_with(&map_layout(81)));
    mcc.request_exit();
    ended(&mcc);

    again.map = 82;
    assert!(
        mcc.start(&again, GRAPHICS).is_err(),
        "a layout of another map"
    );
}

#[test]
fn a_map_that_is_being_saved_is_kept_when_the_players_leave() {
    let _one = alone();
    // The menu is open, so the game stands still. The engine hands the map over at once, or takes its time.
    for slow in [false, true] {
        // The name has the second in it, and both may be saved in the same one.
        let s = Scratch::new(&format!("forge-leave-{slow}"), "made-up", FILES);
        let mcc = mcc(&s);
        SLOW.store(slow, Release);
        mcc.start(&options(4, "rules/forge.bin"), GRAPHICS).unwrap();
        until("play", || mcc.state() == MatchState::Playing);
        mcc.set_paused(true);
        until("the pause", || calls().contains(&"send 0".into()));
        assert!(mcc.save_layout().is_some());
        if slow {
            until("the engine was asked", || {
                calls().contains(&"send 11".into())
            });
        }
        let asked = std::time::Instant::now();
        mcc.request_exit();
        ended(&mcc);
        SLOW.store(false, Release);
        let saved = mcc.take_save_result();
        let Some((_, SaveResult::Saved(name))) = saved else {
            panic!("slow {slow}: {saved:?}")
        };
        assert!(s.0.join("private").join(name).is_file());
        // It goes on when the map is there, not when the time for a map is over.
        assert!(asked.elapsed().as_secs() < 5, "{:?}", asked.elapsed());
        lock(&CALLS).clear();
    }
}

#[test]
fn what_cannot_start_says_why() {
    let _one = alone();
    let s = Scratch::new("refused", "made-up", FILES);
    let mcc = mcc(&s);
    let good = || options(2, "rules/plain.bin");
    let with = |change: fn(&mut MatchOptions)| {
        let mut o = good();
        change(&mut o);
        o
    };
    for (bad, why) in [
        (with(|o| o.title = Title::HaloReach), "another engine"),
        (with(|o| o.mode = 2), "mode"),
        (with(|o| o.players = 1), "players"),
        (with(|o| o.players = 5), "players"),
        (with(|o| o.variant = None), "rule file"),
        (with(|o| o.variant = Some("../x".into())), "rule file"),
        (
            with(|o| o.variant = Some("rules/none.bin".into())),
            "No such file",
        ),
        (
            with(|o| o.layout = Some("Creations/made-up-9-1-1.mvar".into())),
            "layout",
        ),
        (with(|o| o.map = 300), "map"),
        (with(|o| o.seed = Some(0)), "seed"),
        (
            with(|o| (o.mode, o.players) = (1, 3)),
            "built with the change",
        ),
    ] {
        let error = mcc.start(&bad, GRAPHICS).unwrap_err().0;
        assert!(error.contains(why), "{error} / {why}");
    }
    mcc.set_table(Table {
        teams: Some(vec![0, 8]),
        ..Default::default()
    });
    assert!(mcc.start(&good(), GRAPHICS).is_err());
    mcc.set_table(Table::default());
    assert_eq!(calls(), [""; 0], "the engine was not asked");

    mcc.start(&options(2, "rules/bad.bin"), GRAPHICS).unwrap();
    let (reason, words) = ended(&mcc);
    assert!(
        reason == NOT_STARTED && words.contains("refuses the rule file"),
        "{words}"
    );

    REFUSES.store(true, Release);
    mcc.start(&good(), GRAPHICS).unwrap();
    assert_eq!(ended(&mcc).0, NOT_STARTED);
    REFUSES.store(false, Release);

    SILENT.store(true, Release);
    mcc.start(&good(), GRAPHICS).unwrap();
    let (reason, words) = ended(&mcc);
    assert!(
        reason == NOT_STARTED && words.contains("before its first picture"),
        "{words}"
    );
}

#[test]
fn an_engine_that_does_not_end_is_left_behind() {
    let _one = alone();
    let s = Scratch::new("stubborn", "made-up", FILES);
    let mcc = mcc(&s);
    STUBBORN.store(true, Release);
    mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).unwrap();
    until("play", || mcc.state() == MatchState::Playing);
    mcc.request_exit();
    assert_eq!(ended(&mcc).0, 0);
    assert_eq!(FINISHED.load(Acquire), 1, "the graphics were waited for");
    let frames = mcc.frames();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(mcc.frames(), frames, "nothing more is drawn");
    assert!(mcc.needs_restart());
    assert!(mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).is_err());
}

#[test]
fn letters_reach_the_graphics_layer_once() {
    let _one = alone();
    let s = Scratch::new("letters", "made-up", FILES);
    let mcc = mcc(&s);
    LETTERS.store(true, Release);
    mcc.start(&options(2, "rules/plain.bin"), drawing())
        .unwrap();
    until("play", || mcc.state() == MatchState::Playing);
    mcc.request_exit();
    ended(&mcc);
    let calls = calls();
    let at = calls.iter().position(|c| c.starts_with("texture")).unwrap();
    assert_eq!(
        calls[at],
        "texture [1024, 1024, 1, 1, 28, 1, 0, 0, 8, 0, 0], rows of 4096 bytes"
    );
    assert_eq!(calls[at + 1], "view of 7e8, 0");
    let rows = calls[at + 2].strip_prefix("B is in rows ").unwrap();
    let (from, to) = rows.split_once(" to ").unwrap();
    assert_eq!(
        calls[at + 3],
        format!("update 7e8 0 [0, {from}, 0, 1024, {to}, 1] 4096 0")
    );
    assert!(!calls[at + 4].starts_with("update"));
}

#[test]
fn match_controls_wake_an_indefinite_wait_and_close_both_handles() {
    let _one = alone();
    let s = Scratch::new("event", "made-up", FILES);
    let mcc = mcc(&s);
    let before = INFINITE_WAITS.load(Acquire);
    let closed = CLOSED.load(Acquire);
    mcc.start(&options(2, "rules/plain.bin"), GRAPHICS).unwrap();
    until("indefinite wait", || {
        INFINITE_WAITS.load(Acquire) >= before + 2 && mcc.state() == MatchState::Playing
    });
    mcc.set_paused(true);
    until("pause from event", || calls().contains(&"send 0".into()));
    mcc.request_exit();
    assert_eq!(ended(&mcc), (0, "bye".into()));
    assert_eq!(CLOSED.load(Acquire), closed + 2);
}
