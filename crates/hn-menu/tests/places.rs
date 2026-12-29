//! The private folder, and the time before the menu.
mod common;
use common::*;
use hn_menu::*;
use std::{fs, os::unix::fs::symlink, path::Path};

#[test]
fn halo_couch_and_the_game_are_never_used_as_the_private_folder() {
    let s = Scratch::new("refused");
    let game = s.0.join("game");
    fs::create_dir_all(&game).unwrap();
    fs::create_dir_all(s.0.join("halo/Halo Couch.app")).unwrap();
    fs::create_dir_all(s.0.join("halo/runtime")).unwrap();
    symlink(s.0.join("halo/runtime"), s.0.join("harmless")).unwrap();
    for bad in [
        "halo",
        "halo/runtime/new",
        "harmless/new",
        "game",
        "game/x",
        "",
        "a/../b",
    ] {
        assert!(Places::open(&s.0.join(bad), &game).is_err(), "{bad}");
    }
    assert!(Places::open(Path::new("relative"), &game).is_err());
    // The real one, by its real path. Refused before anything is made.
    assert!(Places::open(&halo().join("runtime/Players"), &collection()).is_err());
    assert!(!s.0.join("halo/runtime/new").exists());
    assert!(Places::open(&s.0.join("ours"), &game).is_ok());
}

#[test]
fn a_halo_couch_link_that_leads_nowhere_still_protects_the_saves() {
    let s = Scratch::new("broken-link");
    let game = s.0.join("game");
    fs::create_dir_all(&game).unwrap();
    fs::create_dir_all(s.0.join("halo/runtime")).unwrap();
    let couch = s.0.join("halo/Halo Couch.app");
    symlink(s.0.join("gone/Halo Couch.app"), &couch).unwrap();
    assert!(couch.is_symlink() && !couch.exists());
    for bad in ["halo", "halo/runtime", "halo/runtime/new"] {
        assert!(Places::open(&s.0.join(bad), &game).is_err(), "{bad}");
    }
    assert!(!s.0.join("halo/runtime/new").exists());
    assert!(Places::open(&s.0.join("ours"), &game).is_ok());
}

#[test]
fn forge_maps_are_found_named_and_played() {
    let s = Scratch::new("forge");
    let places = s.places();
    let folder = places.private().join("Creations");
    fs::create_dir_all(&folder).unwrap();
    let mut p = plan();
    mode(&mut p, "forge");
    let request = launch(&p, 2, &places).unwrap();
    assert_eq!(request.kind, Kind::Forge);
    // Named as the host that saves it does: `hn-mcc` makes the start of the name, then a number for the match and one
    // for the copy. What is below finds and reads that name.
    let start = hn_mcc::options::creation_prefix(&hn_h3::RULES, p.level().id);
    let name = format!("{start}77-1.mvar");
    fs::write(places.private().join(&name), [7; 64]).unwrap();
    for other in [
        "halo3-81-0-1.mvar",
        "halo3-081-7-1.mvar",
        "halo5-1-1-1.mvar",
        "x.txt",
    ] {
        fs::write(folder.join(other), [7; 64]).unwrap();
    }
    fs::write(folder.join("halo3-81-9-9.mvar"), "short").unwrap();
    symlink("/etc/hosts", folder.join("halo3-81-8-8.mvar")).unwrap();
    let found = places.creations();
    assert_eq!(found.values().map(Vec::len).sum::<usize>(), 1);
    p.reload_creations(found, Some(&name));
    assert!(p.layout().personal());
    assert!(p.layout().name.starts_with("Forge · "));
    let request = launch(&p, 4, &places).unwrap();
    assert_eq!(request.layout_file(), Some(places.private().join(&name)));
    assert_eq!(
        LaunchRequest::from_json(&request.to_json().unwrap()).unwrap(),
        request
    );
    // It goes on being checked: a file that is gone, or a link to somewhere else, starts nothing.
    let file = places.private().join(&name);
    fs::rename(&file, s.0.join("moved")).unwrap();
    assert!(launch(&p, 4, &places).is_err());
    symlink(s.0.join("moved"), &file).unwrap();
    assert!(launch(&p, 4, &places).is_err());
}

#[test]
fn films_belong_to_one_game_and_links_are_ignored() {
    let s = Scratch::new("films");
    let places = s.places();
    let private = places.private();
    for file in [
        "halo3-4/a.film",
        "halo3-4/deep/b.FILM",
        "halo3odst-4/c.film",
        "halo3-x/d.film",
        "Creations/e.film",
    ] {
        fs::create_dir_all(private.join(file).parent().unwrap()).unwrap();
        fs::write(private.join(file), "film").unwrap();
    }
    symlink("/etc/hosts", private.join("halo3-4/link.film")).unwrap();
    symlink("/etc", private.join("halo3-4/etc")).unwrap();
    let films = places.films(ENGINES);
    let of = |game: &str| films.iter().filter(|f| f.game == game).count();
    assert_eq!((films.len(), of("halo3"), of("halo3odst")), (3, 2, 1));
    let o = Options::default();
    let r = LaunchRequest::for_film(&films[0], &o, &[3, 1], &places, SCREEN).unwrap();
    assert_eq!(
        (r.kind, r.players.len(), r.players[0].controller),
        (Kind::Film, 1, 3)
    );
    assert_eq!(LaunchRequest::from_json(&r.to_json().unwrap()).unwrap(), r);
    assert!(r.match_options().is_err());
}

#[test]
fn settings_come_back_and_a_damaged_file_is_kept() {
    let s = Scratch::new("settings");
    let places = s.places();
    assert_eq!(places.recall(), (Memory::default(), None));
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(3);
    p.options.skulls = 1 << 18;
    p.options.pads[2].invert = true;
    p.turn_favourite(5);
    p.note_played();
    places.remember(&p, true).unwrap();
    let (memory, notice) = places.recall();
    assert!(memory.set_up);
    let again = MatchPlan::from_memory(data(), memory, places.creations());
    assert_eq!(
        (again.favourite_maps(), again.recent_maps()),
        (vec![5], vec![3])
    );
    assert_eq!(
        (again.saved(), &again.options, notice),
        (p.saved(), &p.options, None)
    );
    let file = places.private().join("Lobby.json");
    for n in ["Lobby.json.bad", "Lobby.json.bad1"] {
        fs::write(&file, "{ damaged").unwrap();
        let (memory, notice) = places.recall();
        assert!(memory == Memory::default() && notice.is_some());
        assert_eq!(fs::read(places.private().join(n)).unwrap(), b"{ damaged");
        assert!(!file.exists());
    }
}

/// A file that nobody may read, and one that is damaged.
fn unreadable(file: &Path, closed: bool) -> &'static [u8] {
    use std::os::unix::fs::PermissionsExt;
    let words: &[u8] = b"{ somebody's settings";
    fs::write(file, words).unwrap();
    let mode = if closed { 0o000 } else { 0o600 };
    fs::set_permissions(file, fs::Permissions::from_mode(mode)).unwrap();
    words
}
fn opened(file: &Path) -> Vec<u8> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::read(file).unwrap()
}

#[test]
fn settings_that_cannot_be_read_are_set_aside_before_anything_is_written() {
    let s = Scratch::new("settings-closed");
    let places = s.places();
    let file = places.private().join("Lobby.json");
    let words = unreadable(&file, true);
    let (memory, notice) = places.recall();
    assert!(memory == Memory::default() && notice.is_some());
    assert!(file.exists(), "nothing was saved yet");
    // It can be read again, and still what the menu has now does not come from it.
    fs::write(&file, opened(&file)).unwrap();
    places.remember(&plan(), true).unwrap();
    assert_eq!(opened(&places.private().join("Lobby.json.bad")), words);
    assert!(places.recall().0.set_up);
    // Somebody took it away in the meantime: then ours is an ordinary one.
    unreadable(&file, true);
    assert!(places.recall().1.is_some());
    fs::remove_file(&file).unwrap();
    for _ in 0..2 {
        places.remember(&plan(), true).unwrap();
    }
    assert!(!places.private().join("Lobby.json.bad1").exists());
    // It became unreadable only after the start.
    fs::remove_file(&file).unwrap();
    let words = unreadable(&file, true);
    places.remember(&plan(), true).unwrap();
    assert_eq!(opened(&places.private().join("Lobby.json.bad1")), words);
    assert!(places.recall().0.set_up);
}

#[test]
fn settings_that_can_neither_be_read_nor_set_aside_are_not_written_over() {
    for closed in [true, false] {
        let s = Scratch::new(&format!("settings-stuck-{closed}"));
        let places = s.places();
        let file = places.private().join("Lobby.json");
        let words = unreadable(&file, closed);
        // Every name for a copy is taken.
        for n in 0..100 {
            let name = if n == 0 { String::new() } else { n.to_string() };
            fs::write(places.private().join(format!("Lobby.json.bad{name}")), "x").unwrap();
        }
        // The lobby says so, at the latest when somebody joins on the first page, and that writes nothing.
        let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
        let said = |d: &Desk| d.front.room().notice.clone();
        assert!(!said(&desk).is_empty());
        assert_eq!(said(&desk).contains("will not be saved"), !closed);
        for report in [Report::WarmUp, Report::Ready] {
            desk.line(&report.to_line(), 0.).unwrap();
        }
        desk.press(Zone::SetUp);
        assert!(said(&desk).contains("not saved"), "{}", said(&desk));
        desk.press(Zone::Quit);
        assert_eq!(opened(&file), words);
        // Not even when it can be read again: what the menu has now is not what is in there.
        fs::write(&file, "{}").unwrap();
        assert!(places.remember(&plan(), true).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"{}");
    }
}

#[test]
fn settings_that_cannot_be_read_are_not_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("settings-unread");
    let places = s.places();
    let mut p = plan();
    p.options.pads[2].invert = true;
    places.remember(&p, true).unwrap();
    let file = places.private().join("Lobby.json");
    let theirs = fs::read(&file).unwrap();
    let rights = |mode| fs::Permissions::from_mode(mode);
    fs::set_permissions(&file, rights(0o000)).unwrap();
    let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
    for report in [Report::WarmUp, Report::Ready] {
        desk.line(&report.to_line(), 0.).unwrap();
    }
    desk.press(Zone::SetUp);
    assert!(places.recall().0.set_up, "the new choices are kept");
    let still_there = fs::read_dir(places.private()).unwrap().any(|item| {
        let path = item.unwrap().path();
        path.is_file() && {
            fs::set_permissions(&path, rights(0o600)).unwrap();
            fs::read(&path).unwrap() == theirs
        }
    });
    assert!(still_there, "everybody's settings are gone");
}

/// The disk is full: the new file cannot be made, and the old one would still get another name.
#[test]
fn a_full_disk_does_not_take_the_settings_that_cannot_be_read_out_of_their_place() {
    let s = Scratch::new("settings-full");
    let places = s.places();
    let file = places.private().join("Lobby.json");
    let part = format!("Lobby.json.{}.part", std::process::id());
    let full = places.private().join(part);
    fs::create_dir(&full).unwrap();
    let words = unreadable(&file, true);
    assert!(places.recall().1.is_some());
    assert!(places.remember(&plan(), true).is_err());
    assert_eq!(opened(&file), words);
    // Only a part of it is damaged. What can be read counts, and the next start finds the same.
    let words = r#"{"options":{"volume":35,"fov":"wide"}}"#;
    fs::write(&file, words).unwrap();
    for _ in 0..2 {
        let (memory, notice) = places.recall();
        assert_eq!(memory.options.volume, 35);
        assert!(notice.unwrap().contains("will not be saved"));
        assert_eq!(fs::read_to_string(&file).unwrap(), words);
    }
    // There is room again.
    fs::remove_dir(&full).unwrap();
    places.remember(&plan(), true).unwrap();
    assert!(places.recall().0.set_up);
    let aside = places.private().join("Lobby.json.bad");
    assert_eq!(fs::read_to_string(aside).unwrap(), words);
}

/// A campaign that stopped at a checkpoint: `GAME-MAP.save`, and what is known about it beside it.
fn checkpoint(places: &Places, players: usize) -> (MatchPlan, Progress) {
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(3);
    p.options.difficulty = 2;
    let progress = Progress::of(&launch(&p, players, places).unwrap()).unwrap();
    places.note(&progress).unwrap();
    fs::write(places.saved_game(&progress.name()), "a checkpoint").unwrap();
    (p, progress)
}

#[test]
fn a_mission_goes_on_only_from_a_file_in_the_private_folder() {
    let s = Scratch::new("resume");
    let places = s.places();
    let (p, saved) = checkpoint(&places, 2);
    assert_eq!(places.progress(), std::slice::from_ref(&saved));
    assert_eq!((saved.players, saved.difficulty), (2, 2));
    let fresh = || launch(&p, 2, &places).unwrap();
    let r = fresh().going_on(&saved, &places).unwrap();
    let file = places.saved_game(&saved.name());
    assert_eq!(r.resume.as_ref(), Some(&file));
    assert_eq!(LaunchRequest::from_json(&r.to_json().unwrap()).unwrap(), r);
    // Its difficulty and skulls are the saved ones, whatever the menu says now.
    let mut easy = p.clone();
    easy.options.difficulty = 0;
    let easy = launch(&easy, 2, &places).unwrap();
    assert_eq!(easy.going_on(&saved, &places).unwrap().difficulty, 2);
    // Another number of players does not fit into it.
    let three = launch(&p, 3, &places).unwrap();
    let words = three.going_on(&saved, &places).unwrap_err();
    assert!(words.contains("2 players"), "{words}");

    // Elsewhere, through a link, gone, or empty: nothing starts.
    let elsewhere = s.0.join("elsewhere.save");
    fs::write(&elsewhere, "x").unwrap();
    for bad in [
        elsewhere.clone(),
        "/etc/hosts".into(),
        places.private().join("../elsewhere.save"),
        places.private().join("Saved games/none.save"),
    ] {
        let r = LaunchRequest {
            resume: Some(bad.clone()),
            ..fresh()
        };
        let refused = r.check().and_then(|()| r.check_files(&places));
        assert!(refused.is_err(), "{}", bad.display());
    }
    fs::remove_file(&file).unwrap();
    symlink(&elsewhere, &file).unwrap();
    assert!(places.progress().is_empty());
    assert!(fresh().going_on(&saved, &places).is_err());
    fs::remove_file(&file).unwrap();
    // A save without its note is an older one: nobody knows how many players it was for.
    fs::write(&file, "x").unwrap();
    fs::remove_file(file.with_extension("json")).unwrap();
    assert!(places.progress().is_empty());
}

#[test]
fn a_finished_mission_is_not_offered_again() {
    let s = Scratch::new("finished");
    let places = s.places();
    let (_, saved) = checkpoint(&places, 1);
    let finished = Progress {
        finished: true,
        ..saved
    };
    places.note(&finished).unwrap();
    assert!(places.progress().is_empty());
}

#[test]
fn what_a_match_leaves_is_read_once() {
    let s = Scratch::new("left");
    let places = s.places();
    assert_eq!(places.take_left(), None);
    let ended = Ended {
        seats: vec![Holder {
            name: "Xbox Wireless Controller".into(),
            twin: 1,
            ids: vec!["serial-7".into()],
            kind: Some(hn_input::Kind::DualShock4),
        }],
        completed: true,
    };
    places.leave(&ended).unwrap();
    assert_eq!(places.take_left(), Some(ended));
    assert_eq!(places.take_left(), None);
    // A damaged note counts as none.
    fs::write(places.private().join("Seats.json"), "{").unwrap();
    assert_eq!(places.take_left(), None);
}

fn passed(reports: &[Report]) -> Result<Prepare, String> {
    let mut p = Prepare::new(0.);
    for (i, r) in reports.iter().enumerate() {
        // As it comes from the other process.
        p.take(Report::from_line(&r.to_line())?, i as f64)?;
    }
    Ok(p)
}

#[test]
fn the_menu_opens_only_when_everything_is_prepared() {
    use Report::*;
    let why = Why::MacOsUpdated;
    let mut front = Front::new(plan(), 0.);
    let steps = [
        (Rebuild { why, total: 200 }, 1.),
        (Built(0), 2.),
        (Built(50), 101.),
        (Built(200), 401.),
        (WarmUp, 402.),
    ];
    assert_eq!(front.prepare.title(), "Starting Halo");
    for (report, now) in steps {
        assert!(front.menu().is_none());
        front.prepare.take(report.clone(), now).unwrap();
        if report == Built(50) {
            let p = &front.prepare;
            assert_eq!(p.fraction(), Some(0.25));
            assert_eq!(p.progress(now).unwrap(), "25% · about 5 minutes left");
            assert!(p.detail(60.).starts_with("macOS was updated"));
        }
    }
    assert!(front.menu().is_none());
    front.prepare.take(Ready, 403.).unwrap();
    assert!(front.menu().is_some());
    // An ordinary start builds nothing.
    assert_eq!(passed(&[WarmUp, Ready]).unwrap().stage(), &Stage::Ready);
}

#[test]
fn reports_out_of_order_change_nothing() {
    use Report::*;
    let start = Rebuild {
        why: Why::FirstStart,
        total: 10,
    };
    let none = Rebuild {
        why: Why::FirstStart,
        total: 0,
    };
    let s = start.clone();
    for bad in [
        vec![Ready],
        vec![Built(1)],
        vec![none],
        vec![s.clone(), Ready],
        vec![s.clone(), WarmUp],
        vec![s.clone(), Built(11)],
        vec![s.clone(), Built(5), Built(4)],
        vec![s.clone(), s.clone()],
        vec![s, Built(10), Ready],
        vec![WarmUp, Built(1)],
        vec![WarmUp, Ready, Failed("late".into())],
        vec![Failed("x".into()), Ready],
    ] {
        assert!(passed(&bad).is_err(), "{bad:?}");
    }
    let mut p = passed(&[start]).unwrap();
    let before = p.stage().clone();
    assert!(p.take(Ready, 1.).is_err());
    assert_eq!(p.stage(), &before);
    p.take(Failed("no space".into()), 2.).unwrap();
    assert!(p.detail(60.).contains("no space"));
    assert!(p.try_again(3.) && !p.try_again(3.));
    assert_eq!(p.stage(), &Stage::Checking);
    assert!(Report::from_line("warming up").is_err());
}

#[test]
fn every_reason_and_every_stop_has_words() {
    // The sentences of hn-metal's stamp.rs.
    for (words, why) in [
        ("nothing is prepared yet", Why::FirstStart),
        ("macOS changed from 26C91 to 26D1", Why::MacOsUpdated),
        ("the graphics chip changed from a to b", Why::MacChanged),
        ("the shaders changed", Why::AppUpdated),
        ("the app changed from 1 to 2", Why::AppUpdated),
        ("a.mtl4archive: wrong checksum", Why::Repair),
    ] {
        assert_eq!(Why::from_words(words), why);
    }
    assert_eq!(stop_words(0), None);
    for code in [1, 66, 70, 71, 72, 73, 74, 75] {
        assert!(stop_words(code).is_some());
    }
}
