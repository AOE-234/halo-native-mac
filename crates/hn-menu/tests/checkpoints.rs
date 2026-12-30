//! What a match may do to the checkpoints that lie on the disk already. All of them are made up, in a folder of their own.
mod checkpoints_marks;
mod common;
use common::*;
use hn_menu::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const LONG: Duration = Duration::from_secs(1200);
const SHORT: Duration = Duration::from_secs(20);

/// A match of Halo 3's mission `map` with this many players, going on from `resumed`.
fn run(places: &Places, map: usize, players: usize, resumed: Option<&Path>) -> Checkpoints {
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(map);
    let note = Progress::of(&launch(&p, players, places).unwrap()).unwrap();
    Checkpoints::new(places.clone(), note.name(), Some(note), resumed)
}
/// Every saved game with these bytes that has its own note beside it, by the number of players in that note.
fn kept(places: &Places, bytes: &str) -> Vec<usize> {
    let saves = places.private().join("Saved games");
    let mut found = vec![];
    for folder in [saves.join("older"), saves] {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = file.path();
            if file.extension().is_some_and(|e| e == "save")
                && fs::read(&file).unwrap() == bytes.as_bytes()
            {
                let note = fs::read_to_string(file.with_extension("json")).unwrap();
                let note: Progress = serde_json::from_str(&note).unwrap();
                found.push(note.players);
            }
        }
    }
    found
}
/// As if it had been made that many hours ago.
fn age(file: &Path, hours: u64) {
    made(file, SystemTime::now() - Duration::from_secs(hours * 3600));
}
/// As if it had been made then, and its note with it.
fn made(file: &Path, when: SystemTime) {
    let time = when.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    let save = fs::File::options().write(true).open(file).unwrap();
    save.set_modified(when).unwrap();
    let note = file.with_extension("json");
    let mut words: Value = serde_json::from_slice(&fs::read(&note).unwrap()).unwrap();
    words["save"]["time"] = (time.as_millis() as u64).into();
    fs::write(note, words.to_string()).unwrap();
}
/// The saved games that "Continue" offers, by their words.
fn offered(places: &Places) -> Vec<String> {
    let all = places.progress().into_iter();
    all.map(|p| fs::read_to_string(places.saved_game(&p.file())).unwrap())
        .collect()
}
fn older(places: &Places) -> Vec<PathBuf> {
    let folder = places.private().join("Saved games/older");
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files.map(|f| f.path()).collect()
}

#[test]
fn a_match_from_the_beginning_leaves_the_old_checkpoint_on_the_disk() {
    let s = Scratch::new("keep-old");
    let places = s.places();
    let file = run(&places, 2, 4, None).keep(b"four, far", LONG).unwrap();
    age(&file, 9);
    // One of them plays it alone, twice, and then restarts once more.
    for (n, words) in ["alone 1", "alone 2", "alone 3"].into_iter().enumerate() {
        let mut alone = run(&places, 2, 1, None);
        let file = alone.keep(words.as_bytes(), LONG).unwrap();
        // Its next checkpoint replaces its own.
        let later = format!("{words}, later");
        alone.keep(later.as_bytes(), LONG).unwrap();
        age(&file, 8 - n as u64);
        assert_eq!(fs::read(&file).unwrap(), later.as_bytes());
        assert_eq!(kept(&places, "four, far"), [4], "after {words}");
        assert!(kept(&places, words).is_empty());
        assert_eq!(kept(&places, &later), [1]);
    }
    assert_eq!(kept(&places, "alone 1, later"), [1]);
}

#[test]
fn a_match_that_went_on_from_a_checkpoint_replaces_it() {
    let s = Scratch::new("keep-on");
    let places = s.places();
    let file = run(&places, 2, 2, None).keep(b"far", LONG).unwrap();
    let mut on = run(&places, 2, 2, Some(&file));
    on.keep(b"farther", SHORT).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"farther");
    assert!(
        older(&places).is_empty(),
        "nothing was lost, so nothing is set aside"
    );
    // It counts from the mission's beginning: 20 seconds after 20 minutes are not a short run.
    run(&places, 2, 1, None).keep(b"new", SHORT).unwrap();
    assert_eq!(kept(&places, "farther"), [2]);
}

#[test]
fn every_older_one_is_kept_and_short_runs_push_out_none() {
    let s = Scratch::new("keep-all");
    let places = s.places();
    let other = run(&places, 3, 3, None)
        .keep(b"another mission", LONG)
        .unwrap();
    age(&other, 99);
    run(&places, 3, 1, None)
        .keep(b"another, new", LONG)
        .unwrap();
    for n in 0..10 {
        let words = format!("run {n}");
        let file = run(&places, 2, 1, None)
            .keep(words.as_bytes(), LONG)
            .unwrap();
        age(&file, 50 - n);
    }
    for _ in 0..8 {
        run(&places, 2, 1, None).keep(b"short", SHORT).unwrap();
    }
    let there: Vec<_> = (0..10)
        .filter(|n| kept(&places, &format!("run {n}")) == [1])
        .collect();
    assert_eq!(there, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    // Each mission goes on from the newest run that was really played.
    let mut offered = offered(&places);
    offered.sort();
    assert_eq!(offered, ["another, new", "run 9"]);
    assert_eq!(kept(&places, "short"), [1; 8]);
    assert_eq!(kept(&places, "another mission"), [3]);
    // Eighteen saves with their notes, and nothing half done.
    assert_eq!(older(&places).len(), 36, "{:?}", older(&places));
}

#[test]
fn what_cannot_be_set_aside_is_not_written_over() {
    let s = Scratch::new("keep-stuck");
    let places = s.places();
    let file = run(&places, 2, 4, None).keep(b"four, far", LONG).unwrap();
    let folder = file.with_file_name("older");
    fs::write(&folder, "a file where the folder should be").unwrap();
    let mut alone = run(&places, 2, 1, None);
    alone.keep(b"alone", LONG).unwrap_err();
    // Finishing the mission says nothing about somebody else's checkpoint.
    alone.finish().unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"four, far");
    assert_eq!(places.progress().len(), 1);
    assert_eq!(places.progress()[0].players, 4);
    // As soon as there is a way, it goes on.
    fs::remove_file(&folder).unwrap();
    alone.keep(b"alone", LONG).unwrap();
    assert_eq!(
        (kept(&places, "four, far"), kept(&places, "alone")),
        (vec![4], vec![1])
    );
}

#[test]
fn a_checkpoint_without_a_note_is_set_aside_too() {
    let s = Scratch::new("keep-bare");
    let places = s.places();
    let file = run(&places, 2, 1, None).keep(b"bare", LONG).unwrap();
    fs::remove_file(file.with_extension("json")).unwrap();
    run(&places, 2, 1, None).keep(b"new", LONG).unwrap();
    let there = older(&places);
    assert_eq!(there.len(), 1);
    assert_eq!(fs::read(&there[0]).unwrap(), b"bare");
}

#[test]
fn halo_2_begins_again_for_two_and_their_checkpoint_stays() {
    let s = Scratch::new("keep-halo2");
    let places = s.places();
    let go = |players, resumed: Option<&Path>| {
        let mut p = plan();
        let at = p.data.games.iter().position(|g| g.id == "halo2");
        p.change_title(at.unwrap());
        mode(&mut p, "campaign");
        let note = Progress::of(&launch(&p, players, &places).unwrap()).unwrap();
        assert_eq!(note.begins_again(), players > 1);
        Checkpoints::new(places.clone(), note.name(), Some(note), resumed)
    };
    let first = go(2, None).keep(b"two, far", LONG).unwrap();
    go(2, Some(&first)).keep(b"two, anew", LONG).unwrap();
    assert_eq!(fs::read(&first).unwrap(), b"two, anew");
    assert_eq!(kept(&places, "two, far"), [2]);
    // One player goes on, and that takes its place as in every game.
    go(1, None).keep(b"one, far", LONG).unwrap();
    go(1, Some(&first)).keep(b"one, farther", LONG).unwrap();
    assert!(kept(&places, "one, far").is_empty());
    assert_eq!(kept(&places, "one, farther"), [1]);
}

#[test]
fn whoever_pressed_play_by_mistake_goes_on_from_the_real_checkpoint() {
    let s = Scratch::new("keep-back");
    let places = s.places();
    let first = run(&places, 2, 4, None).keep(b"four, far", LONG).unwrap();
    age(&first, 9);
    run(&places, 2, 1, None).keep(b"oops", SHORT).unwrap();
    let offered = places.progress();
    assert_eq!(offered.len(), 1, "one for each mission");
    assert_eq!(offered[0].players, 4);
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(2);
    let four = launch(&p, 4, &places).unwrap();
    let from = four.going_on(&offered[0], &places).unwrap().resume.unwrap();
    assert_eq!(fs::read(&from).unwrap(), b"four, far");
    // They play on from there, and that is what is offered next.
    run(&places, 2, 4, Some(&from))
        .keep(b"four, farther", SHORT)
        .unwrap();
    let from = places.saved_game(&places.progress()[0].name());
    assert_eq!(places.progress()[0].older, None);
    assert_eq!(fs::read(from).unwrap(), b"four, farther");
    assert_eq!(kept(&places, "four, far"), [4]);
    // Once somebody has really played it anew, that is what they go on with.
    run(&places, 2, 1, None).keep(b"alone, far", LONG).unwrap();
    assert_eq!(places.progress()[0].players, 1);
}

#[test]
fn a_finished_mission_is_offered_again_only_from_a_new_run() {
    let s = Scratch::new("keep-done");
    let places = s.places();
    let mut done = run(&places, 2, 2, None);
    done.keep(b"the end", LONG).unwrap();
    done.finish().unwrap();
    assert!(places.progress().is_empty());
    run(&places, 2, 1, None).keep(b"again", LONG).unwrap();
    assert_eq!(places.progress()[0].players, 1);
}

#[test]
fn what_is_half_written_is_in_nobodys_way() {
    let s = Scratch::new("keep-part");
    let places = s.places();
    let file = run(&places, 2, 1, None).keep(b"far", LONG).unwrap();
    // What the helper files were called once, and another copy of the app is busy with them.
    let folder = file.parent().unwrap();
    for busy in [
        folder.join("new"),
        file.with_file_name(format!(
            "{}.part",
            file.with_extension("json")
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        )),
        places.private().join("Lobby.json.part"),
        places.private().join("Seats.json.part"),
    ] {
        fs::create_dir(busy).unwrap();
    }
    run(&places, 2, 1, Some(&file))
        .keep(b"farther", LONG)
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"farther");
    places.remember(&plan(), true).unwrap();
    places.leave(&Ended::default()).unwrap();
    // One that cannot be kept leaves nothing behind that takes room on a full disk.
    fs::write(folder.join("older"), "a file where the folder should be").unwrap();
    let names = || {
        let all = fs::read_dir(folder).unwrap().flatten();
        let mut all: Vec<_> = all.map(|f| f.file_name()).collect();
        all.sort();
        all
    };
    let before = names();
    run(&places, 2, 1, None).keep(b"again", LONG).unwrap_err();
    assert_eq!(names(), before);
}

#[test]
fn a_stop_while_setting_aside_does_not_keep_later_matches_from_saving() {
    let s = Scratch::new("keep-stop");
    let places = s.places();
    let when = SystemTime::now() - Duration::from_secs(3600);
    // Another folder shows which name a checkpoint from this moment gets.
    let t = Scratch::new("keep-stop-twin");
    let twin = t.places();
    made(&run(&twin, 2, 4, None).keep(b"four", LONG).unwrap(), when);
    run(&twin, 2, 1, None).keep(b"alone", LONG).unwrap();
    let mut names = older(&twin).into_iter();
    let name = names
        .find(|f| f.extension().is_some_and(|e| e == "json"))
        .unwrap();

    let file = run(&places, 2, 4, None).keep(b"four", LONG).unwrap();
    made(&file, when);
    let folder = file.with_file_name("older");
    fs::create_dir(&folder).unwrap();
    // The match was stopped when the note had its second name and the save had not.
    let note = folder.join(name.file_name().unwrap());
    fs::hard_link(file.with_extension("json"), note).unwrap();
    run(&places, 2, 1, None).keep(b"alone", LONG).unwrap();
    assert_eq!(
        (kept(&places, "four"), kept(&places, "alone")),
        (vec![4], vec![1])
    );
}

#[test]
fn what_was_just_set_aside_stays_whatever_the_clock_says() {
    let s = Scratch::new("keep-clock");
    let places = s.places();
    // Six matches while the clock was ahead, all of them longer than the one after it was set right.
    for n in 0..6 {
        let words = format!("ahead {n}");
        let file = run(&places, 2, 1, None)
            .keep(words.as_bytes(), LONG)
            .unwrap();
        made(
            &file,
            SystemTime::now() + Duration::from_secs((1000 + n) * 3600),
        );
    }
    run(&places, 2, 4, None).keep(b"four", LONG / 2).unwrap();
    run(&places, 2, 1, None).keep(b"oops", SHORT).unwrap();
    assert_eq!(kept(&places, "four"), [4]);
    for n in 0..6 {
        assert_eq!(kept(&places, &format!("ahead {n}")), [1]);
    }
}

#[test]
fn restarts_and_finished_matches_never_push_out_the_one_with_the_most_play() {
    for (n, played) in [Some(LONG * 9), None].into_iter().enumerate() {
        let s = Scratch::new(&format!("keep-longest-{n}"));
        let places = s.places();
        let file = run(&places, 2, 4, None)
            .keep(b"four, far", LONG * 9)
            .unwrap();
        age(&file, 90);
        if played.is_none() {
            // As the notes were before they said how long.
            let note = file.with_extension("json");
            let mut old: Progress = serde_json::from_slice(&fs::read(&note).unwrap()).unwrap();
            old.played = None;
            fs::write(note, serde_json::to_vec(&old).unwrap()).unwrap();
        }
        for n in 0..11 {
            // Those that were played to the end took even longer, but nobody goes on with them.
            let mut again = run(&places, 2, 1, None);
            let time = if n % 2 == 0 { LONG } else { LONG * 10 };
            let file = again.keep(format!("again {n}").as_bytes(), time).unwrap();
            if n % 2 == 1 {
                again.finish().unwrap();
            }
            age(&file, 50 - n);
        }
        assert_eq!(kept(&places, "four, far"), [4], "{played:?}");
        // It, and all ten restarts. The eleventh is in the mission's own place.
        let there: Vec<_> = (0..11)
            .filter(|n| kept(&places, &format!("again {n}")) == [1])
            .collect();
        assert_eq!(there, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(older(&places).len(), 22);
        // The newest is offered, and says that a much longer one lies aside.
        let offered = places.progress();
        assert_eq!(offered.len(), 1);
        assert_eq!((offered[0].players, &offered[0].older), (1, &None));
        assert!(offered[0].instead.is_some());
    }
}

#[test]
fn a_new_checkpoint_says_when_it_was_made_while_a_much_longer_one_lies_aside() {
    let s = Scratch::new("keep-instead");
    let places = s.places();
    let file = run(&places, 2, 4, None).keep(b"four, far", LONG).unwrap();
    assert_eq!(places.progress()[0].instead, None);
    age(&file, 9);
    let mut alone = run(&places, 2, 1, None);
    alone.keep(b"alone", LONG / 4).unwrap();
    let offered = &places.progress()[0];
    assert_eq!((offered.players, offered.played), (1, Some(300)));
    assert!(offered.instead.is_some());
    // It has caught up.
    alone.keep(b"alone, far", LONG).unwrap();
    assert_eq!(places.progress()[0].instead, None);
}

#[test]
fn a_checkpoint_from_under_a_minute_is_not_thrown_away() {
    let s = Scratch::new("keep-short");
    let places = s.places();
    let keep = |players, words: &str, seconds| {
        let mut run = run(&places, 2, players, None);
        run.keep(words.as_bytes(), Duration::from_secs(seconds))
            .unwrap()
    };
    age(&keep(2, "two, 45 seconds", 45), 9);
    age(&keep(1, "alone, 20 seconds", 20), 8);
    age(&keep(1, "alone, 50 seconds", 50), 7);
    assert_eq!(kept(&places, "two, 45 seconds"), [2]);
    assert_eq!(kept(&places, "alone, 20 seconds"), [1]);
    // Whoever begins anew and leaves at once wants the one before, back to the first.
    assert_eq!(offered(&places), ["two, 45 seconds"]);
    // One that was really played comes before all of them, wherever it lies.
    age(&keep(3, "three, an hour", 3600), 6);
    keep(1, "alone again", 5);
    assert_eq!(offered(&places), ["three, an hour"]);
    assert_eq!(older(&places).len(), 8);
}

/// The match saves after 30 seconds and after 20 minutes, and is stopped before the second note is in its place.
#[test]
fn a_stop_between_a_checkpoint_and_its_note_does_not_make_it_a_short_one() {
    let s = Scratch::new("keep-half");
    let places = s.places();
    let mut long = run(&places, 2, 4, None);
    let file = long.keep(b"half a minute", LONG / 40).unwrap();
    let note = fs::read(file.with_extension("json")).unwrap();
    let wait = Duration::from_millis(20);
    std::thread::sleep(wait);
    long.keep(b"20 minutes!!!", LONG).unwrap();
    fs::write(file.with_extension("json"), note).unwrap();

    let there = &places.progress()[0];
    assert_eq!((there.players, there.played), (4, None), "nobody knows");
    std::thread::sleep(wait);
    run(&places, 2, 1, None).keep(b"oops", SHORT).unwrap();
    assert_eq!(kept(&places, "20 minutes!!!"), [4]);
    assert_eq!(offered(&places), ["20 minutes!!!"]);
    // Whoever goes on from it and finishes the mission is not told that an older note knew nothing of it.
    let from = places.saved_game(&places.progress()[0].file());
    let mut on = run(&places, 2, 4, Some(&from));
    on.keep(b"on", SHORT).unwrap();
    assert_eq!(places.progress()[0].played, None);
}

/// The disk is full when the note's turn comes: here its helper file has a folder in the way.
#[test]
fn a_checkpoint_whose_note_cannot_be_written_changes_nothing() {
    let s = Scratch::new("keep-no-note");
    let places = s.places();
    let mut long = run(&places, 2, 4, None);
    let file = long.keep(b"half a minute", LONG / 40).unwrap();
    let part = format!("halo3-72.json.{}.part", std::process::id());
    let part = file.with_file_name(part);
    fs::create_dir(&part).unwrap();
    long.keep(b"20 minutes", LONG).unwrap_err();
    assert_eq!(fs::read(&file).unwrap(), b"half a minute");
    assert_eq!(places.progress()[0].played, Some(30));
    run(&places, 2, 1, None).keep(b"alone", LONG).unwrap_err();
    assert!(older(&places).is_empty());
    assert_eq!(offered(&places), ["half a minute"]);
    // The next checkpoint tries again.
    fs::remove_dir(part).unwrap();
    long.keep(b"25 minutes", LONG).unwrap();
    assert_eq!(places.progress()[0].played, Some(1200));
}
