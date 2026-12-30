//! What goes from the lobby to a match and back, through the files between the two programs.
mod by_controller;
mod common;
mod desk_after;
mod desk_saving;
use common::*;
use hn_menu::*;

fn pads(n: usize, buttons: u16) -> Vec<Device> {
    let pad = |place| {
        let mut d = Device {
            place,
            name: format!("Pad {place}"),
            ids: vec![format!("serial-{place}")],
            ..Default::default()
        };
        d.pad.buttons = buttons;
        d
    };
    (0..n).map(pad).collect()
}
/// A lobby that is ready, with two players in a campaign.
fn desk(places: &Places) -> Desk {
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(1);
    places.remember(&p, true).unwrap();
    let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
    for report in [Report::WarmUp, Report::Ready] {
        desk.line(&report.to_line(), 0.).unwrap();
    }
    for (buttons, now) in [(0, 0.1), (Control::SOUTH, 0.2), (0, 0.3), (0, 2.)] {
        desk.pads(&pads(2, buttons), now);
    }
    desk
}
fn launched(desk: &mut Desk) -> LaunchRequest {
    match desk.take_outcomes().remove(0) {
        Outcome::Launch(request) => *request,
        other => panic!("{other:?}"),
    }
}
/// The match changes how player 2's controller works and the volume, as its menu does.
fn change_in_match(places: &Places) {
    let mut p = MatchPlan::from_memory(data(), places.recall().0, places.creations());
    p.options.pads[1].invert = true;
    p.options.volume = 35;
    places.remember(&p, true).unwrap();
}

#[test]
fn what_was_changed_in_a_match_is_there_in_the_lobby_and_stays() {
    let s = Scratch::new("desk-back");
    let places = s.places();
    let mut desk = desk(&places);
    desk.press(Zone::Play);
    let request = launched(&mut desk);
    assert_eq!(request.players[1].ids, ["serial-1"]);
    change_in_match(&places);
    let spare = Holder {
        name: "Spare".into(),
        twin: 0,
        ids: vec!["serial-9".into()],
        kind: Some(hn_input::Kind::GameCube),
    };
    let first = Holder {
        name: "Pad 0".into(),
        twin: 0,
        ids: vec!["serial-0".into()],
        kind: None,
    };
    let seats = vec![first, spare.clone()];
    places
        .leave(&Ended {
            seats: seats.clone(),
            completed: false,
        })
        .unwrap();
    assert_eq!(desk.returned(0, 100.), seats);
    let room = desk.front.room();
    let options = &room.plan.options;
    assert!(options.pads[1].invert && !options.pads[0].invert);
    assert_eq!(options.volume, 35);
    // Player 2 went on with a spare controller.
    let theirs = &room.party.seats[1].device;
    assert_eq!((&theirs.ids, theirs.kind), (&spare.ids, spare.kind));
    assert!(room.played && room.page == ScreenPage::Lobby);
    // The lobby's own saving does not bring the old ones back.
    desk.press(Zone::Settings);
    desk.key(53, false, "");
    assert!(places.recall().0.options.pads[1].invert);
}

#[test]
fn the_next_mission_is_chosen_after_a_finished_one() {
    let s = Scratch::new("desk-next");
    let places = s.places();
    let mut desk = desk(&places);
    let map = |d: &Desk| d.front.room().plan.map_id;
    let end = |completed| Ended {
        completed,
        ..Ended::default()
    };
    places.leave(&end(false)).unwrap();
    desk.returned(0, 10.);
    assert_eq!(map(&desk), 1, "they only left");
    places.leave(&end(true)).unwrap();
    // A match that broke is not a finished one.
    desk.returned(71, 20.);
    assert_eq!(map(&desk), 1);
    places.leave(&end(true)).unwrap();
    desk.returned(0, 30.);
    assert_eq!(map(&desk), 2);
    assert!(desk.front.room().notice.starts_with("Mission complete."));
    // Something more to say does not push that away, and stands alone where there was nothing.
    let next = desk.front.room().notice.clone();
    desk.also("Something was missing.");
    let room = desk.front.room();
    assert_eq!(room.notice, format!("{next} Something was missing."));
    assert!(room.notice_until > 38.);
    // Kept, for the case that somebody turns the Mac off now.
    let again = MatchPlan::from_memory(data(), places.recall().0, places.creations());
    assert_eq!(again.map_id, 2);
    // After the last there is none.
    let last = again.maps.len() - 1;
    desk.front.menu().unwrap().plan.change_map(last);
    places.leave(&end(true)).unwrap();
    desk.returned(0, 40.);
    assert_eq!(map(&desk), last);
    desk.returned(0, 60.);
    desk.also("Something was missing.");
    assert_eq!(desk.front.room().notice, "Something was missing.");
}

/// The checkpoint that a match of mission `map` would have kept, made this many seconds after 1970.
fn checkpoint(places: &Places, map: usize, players: usize, at: u64) -> Progress {
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(map);
    let saved = Progress::of(&launch(&p, players, places).unwrap()).unwrap();
    places.note(&saved).unwrap();
    let file = places.saved_game(&saved.name());
    std::fs::write(&file, format!("mission {map}")).unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(at);
    let file = std::fs::File::options().write(true).open(file).unwrap();
    file.set_modified(when).unwrap();
    saved
}

#[test]
fn after_a_match_the_cursor_is_on_the_chosen_missions_own_checkpoint() {
    let s = Scratch::new("desk-cursor");
    let places = s.places();
    let mut desk = desk(&places);
    let current = |d: &Desk| d.front.room().current().unwrap();
    desk.returned(0, 10.);
    assert_eq!(current(&desk), Zone::Play, "there is none yet");
    // A newer one of another mission is no reason to be led there.
    checkpoint(&places, 4, 1, 2_000);
    desk.returned(0, 20.);
    assert_eq!(current(&desk), Zone::Play);
    // Mission 1 is chosen, and has an older one, saved with two players.
    let own = checkpoint(&places, 1, 2, 1_000);
    desk.returned(0, 30.);
    assert_eq!(current(&desk), Zone::Continue);
    desk.pads(&pads(2, 0), 32.);
    // Return, which presses what the cursor stands on.
    desk.key(36, false, "");
    let request = launched(&mut desk);
    assert_eq!(request.map, Some(own.map));
    assert_eq!(request.resume, Some(places.saved_game(&own.name())));
}

#[test]
fn a_restart_keeps_what_was_changed_and_begins_at_the_beginning() {
    let s = Scratch::new("desk-again");
    let places = s.places();
    let mut desk = desk(&places);
    let mut p = plan();
    mode(&mut p, "campaign");
    p.change_map(1);
    let saved = Progress::of(&launch(&p, 2, &places).unwrap()).unwrap();
    places.note(&saved).unwrap();
    std::fs::write(places.saved_game(&saved.name()), "x").unwrap();
    desk.returned(0, 10.);
    desk.pads(&pads(2, 0), 12.);
    desk.press(Zone::Continue);
    let request = launched(&mut desk);
    assert!(request.resume.is_some());
    change_in_match(&places);
    let again = desk.again(&request);
    assert_eq!((again.resume.as_ref(), again.volume), (None, Some(35)));
    assert!(again.players[1].style.invert && !again.players[0].style.invert);
    again.check().unwrap();
}

#[test]
fn a_match_that_cannot_start_leaves_the_lobby_open() {
    let s = Scratch::new("desk-not");
    let places = s.places();
    let mut desk = desk(&places);
    desk.press(Zone::Play);
    launched(&mut desk);
    let room = desk.front.menu().unwrap();
    (room.in_game, room.busy_text) = (true, "Loading…".into());
    desk.not_started("The disk is full.", 5.);
    let room = desk.front.room();
    assert!(!room.in_game && room.busy_text.is_empty() && !room.played);
    assert!(room.notice.contains("The disk is full."));
    desk.pads(&pads(2, 0), 8.);
    desk.press(Zone::Play);
    assert_eq!(launched(&mut desk).players.len(), 2);
}

#[test]
fn a_match_that_the_game_refuses_names_what_helps() {
    let s = Scratch::new("desk-refused");
    let places = s.places();
    let mut desk = desk(&places);
    let choose = |desk: &mut Desk, rule: &str, map: &str, layout: &str| {
        // Not filtered here, so the lobby offers what the game refuses.
        let plan = &mut desk.front.menu().unwrap().plan;
        title(plan, "haloreach");
        mode(plan, "action-sack");
        plan.expanded(true);
        for (field, name) in [
            (MatchField::Rule, rule),
            (MatchField::Map, map),
            (MatchField::Layout, layout),
        ] {
            let at = plan.choices(field).iter().position(|n| n == name);
            plan.set(field, at.unwrap_or_else(|| panic!("no {name}")));
        }
    };
    let deepscream = {
        choose(&mut desk, "Freeze Tag", "Anchor 9", "Original");
        let mut all = desk.front.room().plan.layouts.iter();
        let one = all.find(|l| l.file.ends_with("anchor9_deepscream9_031.mvar"));
        one.unwrap().name.clone()
    };
    choose(&mut desk, "Freeze Tag", "Anchor 9", &deepscream);
    desk.press(Zone::Play);
    launched(&mut desk);
    desk.refused(5.);
    let room = desk.front.room();
    assert!(!room.in_game && !room.played);
    assert_eq!(room.plan.layout().name, deepscream, "the choice stays");
    assert_eq!(
        room.notice,
        format!("Freeze Tag can’t run on Anchor 9 · {deepscream}.")
    );
    // The map itself: another one helps, not the layout "Original".
    choose(&mut desk, "Freeze Tag", "Anchor 9", "Original");
    desk.pads(&pads(2, 0), 8.);
    desk.press(Zone::Play);
    launched(&mut desk);
    desk.refused(20.);
    let notice = &desk.front.room().notice;
    assert!(!notice.contains("Choose Original"), "{notice}");
    assert_eq!(notice, "Freeze Tag can’t run on Anchor 9.");
    // A film has its own map and rules.
    let film = s.places().private().join("haloreach-1/films/last.film");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(film, "all of it").unwrap();
    desk.last_match_ended(None, 21.);
    desk.pads(&pads(2, 0), 24.);
    desk.press(Zone::Films);
    desk.press(Zone::Film(0));
    assert!(launched(&mut desk).film.is_some());
    desk.refused(30.);
    let notice = &desk.front.room().notice;
    assert!(notice.contains("film"), "{notice}");
    assert!(!notice.contains("Freeze Tag"), "{notice}");
}

#[test]
fn a_stick_that_trembles_paints_nothing() {
    let s = Scratch::new("desk-still");
    let mut desk = desk(&s.places());
    desk.pads(&pads(2, 0), 10.);
    desk.take_changed();
    let mut there = pads(2, 0);
    for i in 0..200 {
        there[0].pad.right_x = (i % 7) * 60 - 180;
        there[1].pad.left_y = (i % 5) * 90;
        desk.pads(&there, 10.1 + f64::from(i) * 0.008);
        assert!(!desk.take_changed() && !desk.is_moving(), "{i}");
    }
    // The page that shows the sticks follows a real push, and nobody else's page does.
    there[0].pad.right_x = 9000;
    desk.pads(&there, 12.);
    assert!(!desk.take_changed());
    desk.press(Zone::Controls);
    desk.pads(&there, 12.1);
    desk.take_changed();
    there[0].pad.right_x = 20000;
    desk.pads(&there, 12.2);
    assert!(desk.take_changed());
}

#[test]
fn a_request_fits_the_screen_that_is_there() {
    let s = Scratch::new("desk-screen");
    let mut desk = desk(&s.places());
    desk.press(Zone::Play);
    let mut request = launched(&mut desk);
    assert_eq!((request.picture.width, request.picture.hz), (3840, 120));
    desk.screen = Screen {
        width: 1920,
        height: 1080,
        hz: 60,
    };
    desk.fit(&mut request);
    let p = &request.picture;
    assert_eq!((p.width, p.height, p.hz), (1920, 1080, 60));
    request.check().unwrap();
}

/// While the files are read only the moving bar is painted again. The words above it need a whole new page.
#[test]
fn the_page_is_painted_anew_when_its_words_change_by_the_time_alone() {
    let s = Scratch::new("desk-words");
    let mut desk = Desk::new(data(), s.places(), SCREEN, 0.);
    // When the whole page is painted, at 100 looks a second.
    let whole = |desk: &mut Desk, from: usize, to: usize| {
        let looks = from..to;
        let painted = looks.filter(|n| {
            desk.pads(&[], *n as f64 / 100.);
            desk.take_changed()
        });
        painted.collect::<Vec<_>>()
    };
    assert_eq!(whole(&mut desk, 0, 2000), [0, 500]);
    assert!(
        desk.front
            .prepare
            .detail(desk.now())
            .contains("Check Mac for a popup.")
    );
    desk.line(&Report::Read.to_line(), 20.).unwrap();
    assert_eq!(whole(&mut desk, 2000, 4000), [2000]);
    assert!(
        !desk
            .front
            .prepare
            .detail(desk.now())
            .contains("Check Mac for a popup.")
    );
}

/// macOS updates make the graphics anew, for minutes, on every core. The page beside it changes about once a second.
#[test]
fn the_page_before_the_menu_is_painted_when_it_changes() {
    let s = Scratch::new("desk-early");
    let mut desk = Desk::new(data(), s.places(), SCREEN, 0.);
    let rebuild = Report::Rebuild {
        why: Why::MacOsUpdated,
        total: 200,
    };
    for report in [rebuild, Report::Built(1)] {
        desk.line(&report.to_line(), 0.).unwrap();
    }
    // How often the window paints in so many seconds, at 120 looks a second.
    let paints = |desk: &mut Desk, from: f64, seconds: f64, buttons: u16| {
        let looks = (0..(seconds * 120.) as usize).map(|n| from + n as f64 / 120.);
        let painted = looks.filter(|now| {
            desk.pads(&pads(1, buttons), *now);
            desk.take_changed() || desk.is_moving()
        });
        painted.count()
    };
    paints(&mut desk, 0., 1., 0);
    let many = paints(&mut desk, 1., 10., 0);
    assert!((9..=12).contains(&many), "{many} in ten seconds");
    desk.line(&Report::Failed("disk full".into()).to_line(), 20.)
        .unwrap();
    paints(&mut desk, 20., 0.1, 0);
    assert_eq!(paints(&mut desk, 21., 5., 0), 0);
    // The bar of "Hold to quit" moves, and is gone when the button is let go of.
    assert_eq!(paints(&mut desk, 30., 0.5, Control::EAST), 60);
    assert_eq!(paints(&mut desk, 30.5, 1., 0), 1);
    assert!(desk.take_outcomes().is_empty());
}

#[test]
fn the_menu_opens_without_a_game_whose_files_are_missing() {
    let s = Scratch::new("desk-without");
    let places = s.places();
    let mut p = plan();
    title(&mut p, "halo4");
    mode(&mut p, "campaign");
    places.remember(&p, true).unwrap();
    let theirs = p.saved();
    let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
    let reports = [
        Report::Without(vec!["halo4".into()]),
        Report::WarmUp,
        Report::Ready,
    ];
    for report in reports {
        desk.line(&report.to_line(), 60.).unwrap();
    }
    let room = desk.front.room();
    let here: Vec<_> = room.plan.data.games.iter().map(|g| &*g.id).collect();
    assert_eq!(here.len(), 6);
    assert!(!here.contains(&"halo4"));
    assert!(
        room.notice.contains("Halo 4") && room.notice_until > 65.,
        "{}",
        room.notice
    );
    // What was chosen in it last is there again once the game is.
    desk.press(Zone::Settings);
    desk.key(53, false, "");
    desk.quit();
    assert_eq!(places.recall().0.games.get("halo4"), Some(&theirs));
    // Not in the middle of something else, and never without any game.
    let mut late = Desk::new(data(), places.clone(), SCREEN, 0.);
    late.line(&Report::WarmUp.to_line(), 1.).unwrap();
    let line = Report::Without(vec!["halo3".into()]).to_line();
    assert!(late.line(&line, 2.).is_err());
    assert_eq!(late.front.room().plan.data.games.len(), 7);
}

#[test]
fn a_game_that_is_back_after_trying_again_is_in_the_menu() {
    let s = Scratch::new("desk-back");
    let places = s.places();
    let mut p = plan();
    title(&mut p, "halo4");
    places.remember(&p, true).unwrap();
    let mut desk = Desk::new(data(), places, SCREEN, 0.);
    let say = |desk: &mut Desk, report: Report| desk.line(&report.to_line(), 60.).unwrap();
    let both = Report::Without(vec!["halo4".into(), "halo2".into()]);
    say(&mut desk, both);
    say(&mut desk, Report::Failed("The drive is gone.".into()));
    desk.press(Zone::TryAgain);
    assert_eq!(desk.take_outcomes(), [Outcome::TryAgain]);
    // One of the two is still missing.
    say(&mut desk, Report::Without(vec!["halo2".into()]));
    say(&mut desk, Report::WarmUp);
    say(&mut desk, Report::Ready);
    let room = desk.front.room();
    let here: Vec<_> = room.plan.data.games.iter().map(|g| &*g.id).collect();
    assert_eq!((here.len(), here.contains(&"halo2")), (6, false));
    assert_eq!(room.plan.game().id, "halo4", "what was chosen last");
    assert!(!room.notice.contains("Halo 4"), "{}", room.notice);
    assert!(room.notice.contains("Halo 2"), "{}", room.notice);
}

#[test]
fn what_play_would_start_is_known_before_it_is_pressed() {
    let s = Scratch::new("desk-ahead");
    let places = s.places();
    let mut desk = desk(&places);
    let still = |d: &mut Desk| d.next_match().map(|(_, still)| still);
    desk.pads(&pads(2, 0), 20.);
    let (before, _) = desk.next_match().expect("two players are there");
    desk.pads(&pads(2, 0), 25.);
    assert!(still(&mut desk).unwrap() >= 5.);
    // Somebody looks at the maps: nobody knows yet what it will be.
    desk.press(Zone::More);
    desk.pads(&pads(2, 0), 40.);
    assert_eq!(still(&mut desk), Some(0.));
    desk.key(53, false, "");
    assert_eq!(still(&mut desk), Some(0.));
    desk.pads(&pads(2, 0), 43.);
    assert_eq!(still(&mut desk), Some(3.));
    // The same that Play starts then, and nothing has moved for it.
    desk.press(Zone::Play);
    assert_eq!(launched(&mut desk), before);
    // A match runs, or a controller has gone.
    desk.front.menu().unwrap().in_game = true;
    assert!(desk.next_match().is_none());
    desk.returned(0, 50.);
    desk.pads(&pads(2, 0), 51.);
    assert!(desk.next_match().is_some());
    desk.pads(&pads(1, 0), 60.);
    assert!(desk.next_match().is_none());
}

#[test]
fn lobby_motion_changes_the_cards_without_restarting_the_preview() {
    let s = Scratch::new("living-cards");
    let mut d = desk(&s.places());
    let (before, idle) = d.next_match().unwrap();
    d.take_card_changes();
    let mut two = pads(2, 0);
    two[0].pad.buttons = Control::WEST;
    two[1].pad.buttons = Control::NORTH;
    two[1].pad.right_x = 15800;
    d.pads(&two, 2.5);
    assert!(d.take_card_changes());
    let (after, now) = d.next_match().unwrap();
    assert_eq!(before, after);
    assert!(now > idle);
    assert_eq!(d.front.room().page, ScreenPage::Lobby);
    assert!(d.take_outcomes().is_empty());
    d.pads(&pads(2, 0), 3.);
    d.pads(&pads(2, 0), 5.);
    d.take_card_changes();
    d.pads(&pads(2, 0), 6.);
    assert!(!d.take_card_changes());
}

#[test]
fn only_the_typing_player_writes_a_name_and_it_goes_to_the_match() {
    let s = Scratch::new("typed-name");
    let places = s.places();
    let mut d = desk(&places);
    d.press(Zone::Seat(1));
    d.press(Zone::InspectSettings);
    d.pads(&pads(2, 0), 3.);
    d.press(Zone::Name);
    d.press(Zone::Key(Key::Letter('A')));
    d.press(Zone::Key(Key::Letter('l')));
    d.press(Zone::Key(Key::Letter('i')));
    d.press(Zone::Key(Key::Done));
    assert_eq!(places.names(), [None, Some("Ali".into()), None, None]);
    let request = d.front.room().request(&places, SCREEN).unwrap();
    assert_eq!(request.players[1].called.as_deref(), Some("Ali"));
    assert_eq!(request.players[1].name, "Pad 1");
    assert_eq!(request.players[0].called, None);
}

#[test]
fn simultaneous_joins_request_independent_short_pulses() {
    let s = Scratch::new("join-pulses");
    let mut d = desk(&s.places());
    d.pads(&pads(4, 0), 3.);
    let mut devices = pads(4, 0);
    devices[2].pad.buttons = Control::START;
    devices[3].pad.buttons = Control::SOUTH;
    d.pads(&devices, 3.12);
    assert_eq!(d.motors(), [false, false, true, true]);
    d.pads(&pads(4, 0), 3.3);
    assert_eq!(d.motors(), [false; 4]);
}
#[test]
fn background_settings_finish_with_the_last_selection_even_when_quitting_at_once() {
    let s = Scratch::new("async-settings");
    let places = s.places();
    let mut d = desk(&places);
    d.background_work();
    d.press(Zone::Settings);
    for _ in 0..9 {
        d.press(Zone::Row(0));
    }
    let expected = d.front.room().plan.options.clone();
    d.quit();
    assert_eq!(places.recall().0.options, expected);
}

#[test]
fn voice_previews_replace_only_the_inserted_letters_and_need_done_to_save() {
    use hn_voice::Played;
    let s = Scratch::new("voice-choices");
    let places = s.places();
    let mut d = desk(&places);
    d.listen_with(Played::says(&["Ali", "Allie", "Aly"]));
    let mut owner = pads(2, 0);
    owner[0].pad.buttons = Control::WEST;
    d.pads(&owner, 2.1);
    d.press(Zone::Seat(0));
    d.press(Zone::InspectSettings);
    d.pads(&pads(2, 0), 3.);
    d.press(Zone::Name);
    for letter in "a-xy".chars() {
        d.press(Zone::Key(Key::Letter(letter)));
    }
    for _ in 0..2 {
        d.press(Zone::Key(Key::Left));
    }
    let mut held = pads(2, 0);
    held[0].pad.buttons = Control::RIGHT_CLICK;
    d.pads(&held, 3.1);
    let typing = |d: &Desk| d.front.room().typing.as_ref().unwrap().clone();
    assert!(matches!(typing(&d).speech, hn_voice::State::Opening));
    d.pads(&held, 3.6);
    d.pads(&held, 5.3);
    d.pads(&held, 5.8);
    assert_eq!(typing(&d).text(), "a-Alixy");
    assert_eq!(typing(&d).choices, ["Ali", "Alli", "Aly"]);
    assert_eq!(d.front.room().current(), Some(Zone::Key(Key::Choice(0))));
    assert!(places.names()[0].is_none());
    d.pads(&pads(2, 0), 5.9);
    let mut right = pads(2, 0);
    right[0].pad.buttons = Control::RIGHT;
    d.pads(&right, 6.);
    assert_eq!(typing(&d).text(), "a-Allixy");
    d.press(Zone::Key(Key::Choice(2)));
    assert_eq!(typing(&d).text(), "a-Alyxy");
    assert_eq!(typing(&d).at, 5);
    d.press(Zone::Key(Key::Done));
    assert_eq!(places.names()[0].as_deref(), Some("a-Alyxy"));
}
#[test]
fn voice_stops_cancels_and_never_requires_a_microphone() {
    use hn_voice::{Played, State, Why};
    let s = Scratch::new("voice-stop");
    let mut d = desk(&s.places());
    let mut owner = pads(2, 0);
    owner[0].pad.buttons = Control::WEST;
    d.pads(&owner, 2.1);
    d.press(Zone::Seat(0));
    d.press(Zone::InspectSettings);
    d.pads(&pads(2, 0), 3.);
    d.press(Zone::Name);
    let state = |d: &Desk| d.front.room().typing.as_ref().unwrap().speech.clone();
    let text = |d: &Desk| d.front.room().typing.as_ref().unwrap().text();
    let mic = Zone::Key(Key::Microphone);
    d.listen_with(Played::says(&["Ali"]).asked_first());
    d.press(mic);
    assert_eq!(state(&d), State::Asking);
    d.permission_panel(true);
    d.set_in_front(false);
    d.pads(&pads(2, 0), 3.2);
    assert_eq!(state(&d), State::Asking);
    d.permission_panel(false);
    d.pads(&pads(2, 0), 3.3);
    d.set_in_front(true);
    d.pads(&pads(2, 0), 8.);
    assert_eq!(state(&d), State::Off);
    d.listen_with(Played::says(&["Ali"]));
    d.press(mic);
    d.pads(&pads(2, 0), 8.5);
    assert!(matches!(state(&d), State::Listening { .. }));
    let mut back = pads(2, 0);
    back[0].pad.buttons = back[0].cancel();
    d.pads(&back, 8.6);
    d.pads(&pads(2, 0), 12.);
    assert!(text(&d).is_empty());
    assert_eq!(state(&d), State::Off);
    d.press(mic);
    d.pads(&pads(2, 0), 12.6);
    let mut stick = pads(2, 0);
    stick[0].pad.buttons = Control::RIGHT_CLICK;
    d.pads(&stick, 12.7);
    d.pads(&pads(2, 0), 13.1);
    assert_eq!(text(&d), "Ali");
    for why in [
        Why::Microphone,
        Why::Speech,
        Why::NoMicrophone,
        Why::NotOnThisMac,
        Why::Broken,
    ] {
        d.listen_with(Played::still(State::Cannot(why)));
        d.press(mic);
        assert_eq!(state(&d), State::Cannot(why));
    }
    d.listen_with(Played::still(State::Nothing));
    d.press(mic);
    assert_eq!(text(&d), "Ali");
    d.press(Zone::Key(Key::Letter('a')));
    assert_eq!(text(&d), "Alia");
    d.listen_with(Played::still(State::Heard(vec![
        "sam.".into(),
        "sammy".into(),
    ])));
    d.press(mic);
    assert_eq!(text(&d), "AliaSam");
    d.pads(&back, 14.);
    d.pads(&pads(2, 0), 14.1);
    assert_eq!(text(&d), "Alia");
    d.listen_with(Played::says(&["Aly"]));
    d.press(mic);
    d.press(Zone::Key(Key::Cancel));
    d.pads(&pads(2, 0), 18.);
    assert!(d.front.room().typing.is_none());
    assert!(s.places().names()[0].is_none());
}
