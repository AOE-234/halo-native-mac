//! What the lobby shows and does around a match: its screen and sound device, the wait, and going on from what it saved.
use super::*;

#[test]
fn a_match_is_told_which_screen_and_sound_device_the_lobby_has() {
    let s = Scratch::new("desk-output");
    let mut desk = desk(&s.places());
    desk.press(Zone::Play);
    let mut request = launched(&mut desk);
    // By itself a match goes where macOS wants it.
    assert_eq!(request.output, Output::default());
    request.output = Output {
        screen: Some(4),
        sound: Some(Sound {
            screen: Some("LG TV".into()),
            speakers: true,
            free: true,
            mac: "BuiltInSpeakerDevice".into(),
        }),
    };
    let text = request.to_json().unwrap();
    assert_eq!(LaunchRequest::from_json(&text).unwrap(), request);
    // A file of an older version does not say.
    let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
    old.as_object_mut().unwrap().remove("output").unwrap();
    let old = LaunchRequest::from_json(&old.to_string()).unwrap();
    assert_eq!(old.output, Output::default());
}

#[test]
fn a_new_sound_device_is_shown_at_once_and_an_old_one_is_not_painted_again() {
    let s = Scratch::new("desk-sound");
    let mut desk = desk(&s.places());
    desk.take_changed();
    desk.hear("LG TV".into());
    assert!(desk.take_changed());
    assert_eq!(desk.front.room().sound, "LG TV");
    desk.hear("LG TV".into());
    assert!(!desk.take_changed());
}

#[test]
fn a_match_that_waits_for_the_last_one_says_so_and_can_be_given_up() {
    let s = Scratch::new("desk-waits");
    let mut desk = desk(&s.places());
    desk.press(Zone::Play);
    launched(&mut desk);
    desk.wait_for_last();
    let room = desk.front.room();
    assert!(room.in_game && room.busy_text.contains("Finishing last match…"));
    // Start would open the menu of a match, which is not here.
    let start = |desk: &mut Desk, buttons, now| desk.pads(&pads(2, buttons), now);
    start(&mut desk, 0, 50.);
    start(&mut desk, Control::START, 50.1);
    desk.key(49, false, " ");
    assert!(!desk.front.room().show_menu);
    assert!(desk.take_outcomes().is_empty());
    // The button that says no, held down.
    start(&mut desk, 0, 51.);
    for n in 0..30 {
        start(&mut desk, Control::EAST, 52. + f64::from(n) / 10.);
    }
    assert!(desk.take_outcomes().contains(&Outcome::StopWaiting));
    desk.stop_waiting();
    let room = desk.front.room();
    assert!(!room.in_game && room.busy_text.is_empty());
    assert_eq!(room.page, ScreenPage::Lobby);
}

/// Whoever leaves a mission that was begun anew and presses "Continue" before its engine has written the first checkpoint.
#[test]
fn continue_goes_on_from_what_the_last_match_saved_at_its_end() {
    let s = Scratch::new("desk-continue");
    let places = s.places();
    let mut desk = desk(&places);
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(1);
    // `resumed`: nothing, so each of them begins the mission anew.
    let mut keep = |difficulty: usize, skulls, words: &[u8]| {
        p.options.difficulty = difficulty;
        let mut note = Progress::of(&launch(&p, 2, &places).unwrap()).unwrap();
        note.skulls = skulls;
        let mut run = Checkpoints::new(places.clone(), note.name(), Some(note), None);
        let played = std::time::Duration::from_secs(600);
        run.keep(words, played).unwrap()
    };
    keep(0, 1, b"older");
    desk.returned(0, 10.);
    desk.pads(&pads(2, 0), 12.);
    desk.press(Zone::Continue);
    let request = launched(&mut desk);
    assert_eq!((request.difficulty, request.skulls), (0, 1));
    desk.wait_for_last();
    let file = keep(3, 0, b"newer");
    desk.last_match_ended(None, 14.);
    let on = desk.after_waiting(request.clone()).unwrap();
    assert_eq!((on.difficulty, on.skulls), (3, 0));
    assert_eq!(on.resume.as_ref(), Some(&file));
    assert_eq!(std::fs::read(file).unwrap(), b"newer");
    // Any other match starts as it was asked for.
    let mut other = request.clone();
    other.resume = None;
    assert_eq!(desk.after_waiting(other.clone()), Some(other));
    // The last match has finished the mission: there is nothing to go on with, and the page says so.
    std::fs::remove_dir_all(places.private().join("Saved games")).unwrap();
    desk.last_match_ended(None, 16.);
    assert_eq!(desk.after_waiting(request), None);
    let room = desk.front.room();
    assert!(
        !room.in_game && room.notice == "Checkpoint not found.",
        "{}",
        room.notice
    );
}

#[test]
fn what_the_last_match_saved_at_its_end_appears_without_moving_anybody() {
    let s = Scratch::new("desk-ended");
    let mut desk = desk(&s.places());
    desk.press(Zone::Settings);
    let page = desk.front.room().page;
    let films = s.places().private().join("halo3-1/films");
    std::fs::create_dir_all(&films).unwrap();
    std::fs::write(films.join("last.film"), "all of it").unwrap();
    assert!(desk.front.room().films.is_empty());
    desk.last_match_ended(None, 60.);
    let room = desk.front.room();
    assert_eq!((room.films.len(), room.page), (1, page));
    desk.last_match_ended(Some("It was closed."), 61.);
    assert_eq!(desk.front.room().notice, "It was closed.");
}
