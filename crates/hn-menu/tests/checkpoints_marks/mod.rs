//! What is marked as finished, what is offered after that, and that nothing is written through a link.
use super::*;

#[test]
fn a_finished_run_does_not_hide_what_others_have_not_finished() {
    let s = Scratch::new("keep-half-mission");
    let places = s.places();
    let four = run(&places, 2, 4, None).keep(b"four, half", LONG).unwrap();
    age(&four, 9);
    let mut alone = run(&places, 2, 1, None);
    alone.keep(b"alone, the end", LONG * 2).unwrap();
    alone.finish().unwrap();
    assert_eq!(offered(&places), ["four, half"]);
    assert_eq!(places.progress()[0].players, 4);
}

#[test]
fn whoever_goes_on_from_an_older_one_and_finishes_is_not_offered_it_again() {
    for saves_on_the_way in 0..3 {
        let s = Scratch::new(&format!("keep-over-{saves_on_the_way}"));
        let places = s.places();
        let from = |places: &Places| places.saved_game(&places.progress()[0].file());
        let four = run(&places, 2, 4, None).keep(b"four, 1", LONG).unwrap();
        age(&four, 9);
        let alone = run(&places, 2, 1, None).keep(b"alone", SHORT).unwrap();
        age(&alone, 8);
        // Each evening they go on from where they were, and somebody else plays a moment in between.
        for n in 0..saves_on_the_way {
            let mut on = run(&places, 2, 4, Some(&from(&places)));
            let words = format!("four, {}", n + 2);
            let file = on.keep(words.as_bytes(), LONG).unwrap();
            age(&file, 7 - 2 * n);
            assert_eq!(offered(&places), [words]);
            let file = run(&places, 2, 1, None).keep(b"alone", SHORT).unwrap();
            age(&file, 6 - 2 * n);
        }
        let last = from(&places);
        assert!(last.starts_with(places.private().join("Saved games/older")));
        let there = older(&places).len();
        run(&places, 2, 4, Some(&last)).finish().unwrap();
        // The one who played alone for a moment, before that, does not keep the mission open for ever.
        assert!(offered(&places).is_empty(), "{saves_on_the_way}");
        assert_eq!(kept(&places, "four, 1"), [4], "it is still on the disk");
        assert_eq!(older(&places).len(), there);
    }
}

/// Finished from the mission's own place, after a checkpoint of its own.
#[test]
fn a_finished_run_is_over_back_to_where_it_began() {
    let s = Scratch::new("keep-over-own");
    let places = s.places();
    let four = run(&places, 2, 4, None).keep(b"four", LONG).unwrap();
    age(&four, 9);
    let alone = run(&places, 2, 1, None).keep(b"alone", LONG).unwrap();
    age(&alone, 8);
    let folder = alone.with_file_name("older");
    let mut names = older(&places).into_iter();
    let first = names.find(|f| f.extension().unwrap() == "save").unwrap();
    assert!(first.starts_with(folder));
    let mut on = run(&places, 2, 4, Some(&first));
    let file = on.keep(b"four, on", LONG).unwrap();
    // They leave, come back to it, and finish.
    let mut on = run(&places, 2, 4, Some(&file));
    on.finish().unwrap();
    assert_eq!(offered(&places), ["alone"]);
    on.finish().unwrap();
    assert_eq!(kept(&places, "four"), [4]);
}

#[test]
fn a_helper_file_never_writes_through_a_link() {
    let s = Scratch::new("keep-link");
    let places = s.places();
    let mut four = run(&places, 2, 4, None);
    let file = four.keep(b"four", LONG).unwrap();
    let precious = s.0.join("precious");
    fs::write(&precious, "the player's").unwrap();
    let private = places.private();
    for name in [
        "Saved games/halo3-72.save",
        "Saved games/halo3-72.json",
        "Lobby.json",
        "Seats.json",
    ] {
        let part = private.join(format!("{name}.{}.part", std::process::id()));
        std::os::unix::fs::symlink(&precious, part).unwrap();
    }
    four.keep(b"four, on", LONG).unwrap();
    places.remember(&plan(), true).unwrap();
    places.leave(&Ended::default()).unwrap();
    assert_eq!(fs::read(&precious).unwrap(), b"the player's");
    assert_eq!(fs::read(&file).unwrap(), b"four, on");
    for name in ["Lobby.json", "Seats.json", "Saved games/halo3-72.json"] {
        assert!(!private.join(name).is_symlink(), "{name}");
    }
    assert!(places.recall().0.set_up);
}

/// A copy of the saved games lies elsewhere, and a link leads there.
#[test]
fn nothing_is_set_aside_or_marked_through_a_link() {
    let s = Scratch::new("keep-linked");
    let places = s.places();
    let all = |folder: &Path| {
        let files = fs::read_dir(folder).unwrap().flatten();
        let mut all: Vec<_> = files
            .filter(|f| f.path().is_file())
            .map(|f| (f.file_name(), fs::read(f.path()).unwrap()))
            .collect();
        all.sort();
        all
    };
    let link = |from: &Path, to: &Path| {
        fs::rename(from, to).unwrap();
        std::os::unix::fs::symlink(to, from).unwrap();
    };
    let four = run(&places, 2, 4, None).keep(b"four", LONG).unwrap();
    age(&four, 9);
    run(&places, 2, 1, None).keep(b"alone", SHORT).unwrap();
    let from = places.saved_game(&places.progress()[0].file());
    let file = run(&places, 2, 4, Some(&from))
        .keep(b"four, on", LONG)
        .unwrap();
    let (folder, backup) = (file.with_file_name("older"), s.0.join("backup"));
    link(&folder, &backup);
    let before = all(&backup);
    // A new match cannot set the one there aside, so it does not write over it.
    run(&places, 2, 1, None).keep(b"alone", LONG).unwrap_err();
    assert_eq!(fs::read(&file).unwrap(), b"four, on");
    // Whoever goes on from it and finishes marks their own, and not what they once came from.
    let mut on = run(&places, 2, 4, Some(&file));
    on.keep(b"four, the end", LONG).unwrap();
    on.finish().unwrap_err();
    assert_eq!(fs::read(&file).unwrap(), b"four, the end");
    let note = fs::read_to_string(file.with_extension("json")).unwrap();
    assert!(note.contains("\"finished\": true"), "{note}");
    assert!(all(&backup) == before, "the copy was changed");
    // The same for the folder above.
    let (saves, backup) = (places.private().join("Saved games"), s.0.join("all"));
    link(&saves, &backup);
    let before = all(&backup);
    run(&places, 2, 1, None).keep(b"alone", LONG).unwrap_err();
    let mut on = run(&places, 2, 4, Some(&file));
    on.keep(b"on", LONG).unwrap_err();
    on.finish().unwrap_err();
    assert!(all(&backup) == before, "the copy was changed");
}

/// What the match went on from has a note that cannot be read, is about another saved game, or is gone.
#[test]
fn finishing_leaves_a_note_alone_that_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    for how in ["closed", "damaged", "other", "gone"] {
        let s = Scratch::new(&format!("keep-ancestor-{how}"));
        let places = s.places();
        let four = run(&places, 2, 4, None).keep(b"four", LONG).unwrap();
        age(&four, 9);
        run(&places, 2, 1, None).keep(b"alone", SHORT).unwrap();
        let from = places.saved_game(&places.progress()[0].file());
        let mut on = run(&places, 2, 4, Some(&from));
        on.keep(b"four, the end", LONG).unwrap();
        let note = from.with_extension("json");
        let mode = |mode| fs::set_permissions(&note, fs::Permissions::from_mode(mode)).unwrap();
        match how {
            "closed" => mode(0o000),
            "damaged" => fs::write(&note, "{ damaged").unwrap(),
            "other" => fs::write(&from, "another saved game").unwrap(),
            _ => fs::remove_file(&note).unwrap(),
        }
        let there = fs::symlink_metadata(&note).is_ok();
        let before = (how != "closed").then(|| fs::read(&note).ok());
        on.finish().unwrap();
        assert_eq!(fs::symlink_metadata(&note).is_ok(), there, "{how}");
        match before {
            Some(before) => assert_eq!(fs::read(&note).ok(), before, "{how}"),
            None => {
                assert!(fs::read(&note).is_err(), "it is another file now");
                mode(0o600);
                let note: Progress = serde_json::from_slice(&fs::read(&note).unwrap()).unwrap();
                assert!(!note.finished && note.from.is_none());
            }
        }
        // Their own is over all the same.
        let own = places.saved_game("halo3-72").with_extension("json");
        let own: Progress = serde_json::from_slice(&fs::read(own).unwrap()).unwrap();
        assert!(own.finished, "{how}");
    }
}

#[test]
fn whoever_goes_on_from_a_short_run_is_not_sent_back_to_its_beginning() {
    let s = Scratch::new("keep-short-on");
    let places = s.places();
    let first = run(&places, 2, 2, None).keep(b"first", SHORT).unwrap();
    age(&first, 9);
    let mistake = run(&places, 2, 1, None).keep(b"mistake", SHORT).unwrap();
    age(&mistake, 8);
    assert_eq!(offered(&places), ["first"]);
    let from = places.saved_game(&places.progress()[0].file());
    let mut on = run(&places, 2, 2, Some(&from));
    on.keep(b"first, on", SHORT).unwrap();
    assert_eq!(offered(&places), ["first, on"]);
}

#[test]
fn a_run_by_mistake_does_not_keep_a_finished_mission_open() {
    let s = Scratch::new("keep-mistake");
    let places = s.places();
    let real = run(&places, 2, 4, None).keep(b"real", LONG).unwrap();
    age(&real, 9);
    let mistake = run(&places, 2, 4, None).keep(b"mistake", SHORT).unwrap();
    age(&mistake, 8);
    // They go on from the real one and finish without another checkpoint.
    let from = places.saved_game(&places.progress()[0].file());
    run(&places, 2, 4, Some(&from)).finish().unwrap();
    assert!(offered(&places).is_empty());
    assert_eq!(kept(&places, "mistake"), [4], "it is still on the disk");
    // Whoever begins it once more has not finished that one, however short it is.
    let again = run(&places, 2, 4, None).keep(b"again", SHORT).unwrap();
    made(&again, SystemTime::now() + Duration::from_secs(60));
    assert_eq!(offered(&places), ["again"]);
}

/// A power cut after the checkpoint has its place, and before its note has.
#[test]
fn a_first_checkpoint_whose_note_was_still_on_its_way_is_offered() {
    let s = Scratch::new("keep-on-its-way");
    let places = s.places();
    let file = run(&places, 2, 3, None).keep(b"first", LONG).unwrap();
    let note = file.with_extension("json");
    let on_its_way = file.with_file_name("halo3-72.json.4711.part");
    // One about another saved game says nothing.
    let other = file.with_file_name("halo3-72.json.1.part");
    let words = fs::read_to_string(&note).unwrap();
    let mut wrong: Value = serde_json::from_str(&words).unwrap();
    wrong["save"]["size"] = 1.into();
    fs::write(other, wrong.to_string()).unwrap();
    fs::rename(&note, &on_its_way).unwrap();
    assert_eq!(offered(&places), ["first"]);
    assert_eq!(places.progress()[0].played, Some(LONG.as_secs()));
    // Another match makes room for itself, and the note comes along.
    run(&places, 2, 1, None).keep(b"alone", LONG).unwrap();
    assert_eq!(kept(&places, "first"), [3]);
}
