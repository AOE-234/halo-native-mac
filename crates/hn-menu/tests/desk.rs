//! What goes from the lobby to a match and back, through the files between the two programs.
mod common;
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
    };
    let first = Holder {
        name: "Pad 0".into(),
        twin: 0,
        ids: vec!["serial-0".into()],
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
    assert_eq!(room.party.seats[1].device.ids, spare.ids);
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
    // Kept, for the case that somebody turns the Mac off now.
    let again = MatchPlan::from_memory(data(), places.recall().0, places.creations());
    assert_eq!(again.map_id, 2);
    // After the last there is none.
    let last = again.maps.len() - 1;
    desk.front.menu().unwrap().plan.change_map(last);
    places.leave(&end(true)).unwrap();
    desk.returned(0, 40.);
    assert_eq!(map(&desk), last);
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

#[test]
fn a_control_changed_with_left_and_right_is_kept_when_start_goes_back_to_the_game() {
    use InputAction as A;
    let s = Scratch::new("desk-start");
    let places = s.places();
    let mut desk = desk(&places);
    desk.press(Zone::Play);
    let request = launched(&mut desk);

    // The match's own menu, in the other program. It writes the file whenever the menu asks for it, and only then.
    let mut room = Room::new(MatchPlan::from_memory(
        data(),
        places.recall().0,
        places.creations(),
    ));
    room.party.seats = pads(2, 0).into_iter().map(Seat::new).collect();
    room.sync_party_size();
    room.in_game = true;
    let press = |room: &mut Room, action| {
        room.accept([action]);
        let commands = std::mem::take(&mut room.commands);
        if commands.contains(&Command::Save) {
            places.remember(&room.plan, true).unwrap();
        }
        let resumes = commands.contains(&Command::Resume);
        room.show_menu &= !resumes;
        resumes
    };
    press(&mut room, A::Menu(1));
    press(&mut room, A::North(1));
    assert_eq!((room.page, room.seat), (ScreenPage::Controls, 1));
    // Look sensitivity one step up, and the line below it, inverted look, turned on. Then straight back with Start.
    press(&mut room, A::Move(1, 0));
    press(&mut room, A::Move(0, 1));
    press(&mut room, A::Move(1, 0));
    assert!(press(&mut room, A::Menu(1)), "Start goes on with the game");

    let right = |style: &PadStyle| (style.sensitivity, style.invert) == (110, true);
    let kept = places.recall().0.options;
    assert!(right(&kept.pads[1]) && kept.pads[0] == PadStyle::default());
    // A restart and the lobby have it too.
    assert!(right(&desk.again(&request).players[1].style));
    desk.returned(0, 50.);
    assert!(right(&desk.front.room().plan.options.pads[1]));

    // The arrows on the page, for a mouse, are the same.
    press(&mut room, A::Menu(0));
    press(&mut room, A::North(0));
    assert_eq!((room.page, room.seat), (ScreenPage::Controls, 0));
    room.act(Zone::Adjust(5, 1));
    assert!(room.commands.contains(&Command::Save));
    // What is at its end already changes nothing, so there is nothing to write.
    room.plan.options.pads[0].dead_zone = 30;
    room.commands.clear();
    room.act(Zone::Adjust(5, 1));
    assert!(!room.commands.contains(&Command::Save));
}

#[test]
fn a_setting_changed_right_before_quitting_is_kept() {
    let s = Scratch::new("desk-quit");
    let places = s.places();
    let mut desk = desk(&places);
    desk.press(Zone::Settings);
    let volume = Setting::ALL.iter().position(|s| *s == Setting::Volume);
    desk.press(Zone::Adjust(volume.unwrap(), 1));
    desk.press(Zone::Quit);
    assert_eq!(desk.take_outcomes(), [Outcome::Quit]);
    assert_eq!(places.recall().0.options.volume, 80);
}
