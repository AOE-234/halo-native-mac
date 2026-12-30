//! What the desk keeps in the settings file, and when it writes it.
use super::*;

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
    room.act(Zone::Adjust(6, 1));
    assert!(room.commands.contains(&Command::Save));
    // What is at its end already changes nothing, so there is nothing to write.
    room.plan.options.pads[0].dead_zone = 30;
    room.commands.clear();
    room.act(Zone::Adjust(6, 1));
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

/// The page of the first start also comes when the file is there and cannot be read.
#[test]
fn quitting_on_the_first_page_does_not_write_over_a_file_that_could_not_be_read() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let s = Scratch::new("desk-unreadable");
    let places = s.places();
    let mut chosen = plan();
    chosen.options.volume = 35;
    places.remember(&chosen, true).unwrap();
    let file = s.0.join("private/Lobby.json");
    let before = fs::read(&file).unwrap();
    let readable = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    // Command-Q or the window's own button, and the button on the page.
    for on_page in [false, true] {
        readable(0o000);
        let mut desk = Desk::new(data(), places.clone(), SCREEN, 0.);
        for report in [Report::WarmUp, Report::Ready] {
            desk.line(&report.to_line(), 0.).unwrap();
        }
        assert_eq!(desk.front.room().page, ScreenPage::Setup);
        if on_page {
            desk.press(Zone::Quit);
        } else {
            desk.quit();
        }
        assert_eq!(desk.take_outcomes(), [Outcome::Quit]);
        readable(0o600);
        assert!(fs::read(&file).unwrap() == before, "{on_page}");
    }
}

#[test]
fn a_removed_player_leaves_the_others_their_own_controls_in_the_file_too() {
    let s = Scratch::new("desk-remove");
    let places = s.places();
    let mut desk = desk(&places);
    desk.front.menu().unwrap().plan.options.pads[1].invert = true;
    desk.press(Zone::Remove(0));
    assert_eq!(desk.front.room().party.seats.len(), 1);
    assert!(desk.front.room().plan.options.pads[0].invert);
    let kept = places.recall().0.options.pads;
    assert!(kept[0].invert && !kept[1].invert);
}

/// Quits in one of three ways: Command-Q or the window's own button, the button on the page, the line in the settings.
fn quit(desk: &mut Desk, how: usize) {
    match how {
        0 => desk.quit(),
        1 => desk.press(Zone::Quit),
        _ => {
            desk.press(Zone::Settings);
            let line = Setting::ALL.iter().position(|s| *s == Setting::Quit);
            desk.press(Zone::Row(line.unwrap()));
        }
    }
    assert_eq!(desk.take_outcomes(), [Outcome::Quit]);
}
/// Goes on to the next game, and gives its name.
fn next_game(desk: &mut Desk) -> String {
    let before = desk.front.room().plan.game().id.clone();
    desk.pads(&pads(2, Control::RB), 3.);
    desk.pads(&pads(2, 0), 3.1);
    let chosen = desk.front.room().plan.game().id.clone();
    assert_ne!(chosen, before);
    chosen
}
fn remembered(places: &Places) -> MatchPlan {
    MatchPlan::from_memory(data(), places.recall().0, places.creations())
}

#[test]
fn quitting_saves_what_was_chosen_here_and_nothing_else() {
    let s = Scratch::new("desk-quit-only");
    let places = s.places();
    let file = places.private().join("Lobby.json");
    let state = || {
        let time = std::fs::metadata(&file).unwrap().modified().unwrap();
        (std::fs::read(&file).unwrap(), time)
    };
    for how in 0..3 {
        // Another copy, or an older one of the app, has saved something newer. Nothing was changed here.
        let mut idle = desk(&places);
        change_in_match(&places);
        let newer = state();
        quit(&mut idle, how);
        assert!(state() == newer, "{how}");

        let mut desk = desk(&places);
        let chosen = next_game(&mut desk);
        change_in_match(&places);
        quit(&mut desk, how);
        let kept = remembered(&places);
        assert_eq!(kept.game().id, chosen, "{how}");
        assert_eq!(kept.options.volume, 35, "{how}");
        assert!(kept.options.pads[1].invert, "{how}");
    }
    // While a match runs, its own menu keeps the file. This one has the older settings.
    let mut desk = desk(&places);
    next_game(&mut desk);
    desk.front.menu().unwrap().in_game = true;
    change_in_match(&places);
    let newer = state();
    quit(&mut desk, 1);
    assert!(state() == newer);
}

#[test]
fn whoever_only_goes_to_another_game_keeps_the_newer_map_of_the_one_before() {
    let s = Scratch::new("desk-quit-map");
    let places = s.places();
    let (mut a, mut b) = (desk(&places), desk(&places));
    a.front.menu().unwrap().plan.change_map(3);
    a.quit();
    let chosen = next_game(&mut b);
    b.quit();
    let mut kept = remembered(&places);
    assert_eq!(kept.game().id, chosen);
    title(&mut kept, "halo3");
    assert_eq!((kept.mode().id.as_str(), kept.map_id), ("campaign", 3));
    // A map that was chosen here is kept, of whichever game.
    let mut c = desk(&places);
    c.front.menu().unwrap().plan.change_map(5);
    let chosen = next_game(&mut c);
    c.quit();
    let mut kept = remembered(&places);
    assert_eq!(kept.game().id, chosen);
    title(&mut kept, "halo3");
    assert_eq!(kept.map_id, 5);
}

/// Somebody has read the settings and is about to replace them.
#[test]
fn two_that_save_at_once_lose_nothing() {
    let s = Scratch::new("desk-turn");
    let places = s.places();
    let mut desk = desk(&places);
    let file = places.private().join("Lobby.json");
    let read =
        || -> serde_json::Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
    let turn = lock_file(&places.private().join("Settings.lock")).unwrap();
    let volume = Setting::ALL.iter().position(|s| *s == Setting::Volume);
    let louder = Zone::Adjust(volume.unwrap(), 1);
    desk.press(Zone::Settings);
    let was = read()["options"]["volume"].as_u64().unwrap();

    turn.lock().unwrap();
    let mut theirs = read();
    theirs["options"]["fov"] = 101.into();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            std::fs::write(&file, theirs.to_string()).unwrap();
            turn.unlock().unwrap();
        });
        desk.press(louder);
    });
    let now = read();
    assert_eq!(now["options"]["fov"], 101);
    assert_eq!(now["options"]["volume"], was + 5);

    // It takes much too long. That is said, nothing is written, and the next change brings this one along.
    turn.lock().unwrap();
    desk.press(louder);
    assert!(desk.front.room().notice.contains("not saved"));
    assert!(read() == now);
    turn.unlock().unwrap();
    desk.press(louder);
    assert_eq!(read()["options"]["volume"], was + 15);
}
