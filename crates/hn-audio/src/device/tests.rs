use super::*;

fn player(uid: &str, name: &str, way: &[u8; 4]) -> Player {
    Player {
        id: name.len() as u32,
        uid: uid.into(),
        name: name.into(),
        way: *way,
    }
}
fn mac() -> Player {
    player(SPEAKERS, "MacBook Pro Speakers", b"bltn")
}
fn television() -> Player {
    player(TV_UID, "LG TV", b"hdmi")
}
/// In the form macOS gives those of real screens: maker and model first; the end is made up.
const TV_UID: &str = "1E6D0777-0000-0000-0101-010300000001";
fn screen(name: &str) -> Screen {
    let model = if name == "LG TV" { "1E6D0777" } else { "" };
    Screen {
        name: name.into(),
        model: model.into(),
    }
}
fn chosen(now: &str, there: &[Player], on: Option<&str>) -> Option<String> {
    choose(now, there, on.map(screen).as_ref(), false).map(|p| p.uid.clone())
}
const TV: Option<&str> = Some("LG TV");

#[test]
fn whatever_the_mac_plays_on_wins_unless_it_is_its_own_speakers() {
    let there = [
        mac(),
        television(),
        player("pods", "AirPods", b"blue"),
        player("usb", "Speaker", b"usb "),
        player("jack", "External Headphones", b"bltn"),
        player("air", "Kitchen", b"airp"),
    ];
    for now in ["pods", "usb", "jack", "air", TV_UID, "", "gone"] {
        assert_eq!(chosen(now, &there, TV), None, "{now}");
    }
}
#[test]
fn the_television_is_heard_when_the_mac_is_on_its_own_speakers() {
    assert_eq!(
        chosen(SPEAKERS, &[mac(), television()], TV),
        Some(TV_UID.into())
    );
    let monitor = player("dp", "DELL", b"dprt");
    assert_eq!(
        chosen(SPEAKERS, &[monitor, mac()], Some("DELL")),
        Some("dp".into())
    );
    // It is called something else as a sound device, but is the same one.
    let other = Screen {
        name: "LG TV SSCR2".into(),
        ..screen("LG TV")
    };
    let there = [mac(), television()];
    let its = choose(SPEAKERS, &there, Some(&other), false);
    assert_eq!(its.map(|p| &*p.uid), Some(TV_UID));
    // The app is on the Mac's own screen, or the monitor has no speakers.
    assert_eq!(chosen(SPEAKERS, &[mac(), television()], None), None);
    assert_eq!(chosen(SPEAKERS, &[mac()], TV), None);
}
#[test]
fn of_several_screens_the_one_with_the_picture() {
    let there = [player("dell", "DELL", b"dprt"), television(), mac()];
    assert_eq!(chosen(SPEAKERS, &there, TV), Some(TV_UID.into()));
    assert_eq!(chosen(SPEAKERS, &there, Some("DELL")), Some("dell".into()));
    assert_eq!(chosen(SPEAKERS, &there, Some("Projector")), None);
}
#[test]
fn headphones_come_before_the_television() {
    for (uid, way) in [("pods", b"blue"), ("le", b"blea"), ("jack", b"bltn")] {
        let there = [television(), mac(), player(uid, "Mine", way)];
        assert_eq!(chosen(SPEAKERS, &there, TV), Some(uid.into()));
        assert_eq!(chosen(SPEAKERS, &there, None), Some(uid.into()));
    }
    // A controller on its cable is no headphone, and neither are things that nobody has chosen.
    for way in [b"usb ", b"airp", b"virt", b"grup"] {
        let there = [mac(), player("other", "Controller", way), television()];
        assert_eq!(chosen(SPEAKERS, &there, TV), Some(TV_UID.into()));
    }
}

const S: u64 = 1_000_000_000;
fn pods() -> Player {
    player("pods", "AirPods", b"blue")
}
/// The app was opened on the television, with the Mac on its own speakers.
fn route() -> Route {
    Route {
        state: State {
            screen: TV.map(screen),
            speakers: false,
            free: true,
            mac: SPEAKERS.into(),
        },
        ..Route::default()
    }
}

#[test]
fn whatever_is_chosen_on_the_mac_wins_and_stays() {
    let (mut r, tv) = (route(), television().id);
    let all = [mac(), television(), pods()];
    assert_eq!(r.look(SPEAKERS, &[mac(), television()], 0), tv);
    // AirPods come, and macOS or the player takes them. Later the player wants the Mac's own speakers.
    assert_eq!(r.look("pods", &all, 10 * S), 0);
    assert_eq!(r.look(SPEAKERS, &all, 20 * S), 0);
    // Whatever comes and goes after that.
    assert_eq!(r.look(SPEAKERS, &[mac(), television()], 90 * S), 0);
    assert_eq!(r.look(SPEAKERS, &all, 91 * S), 0);
    // The next match is told.
    let mut next = Route {
        state: r.state.clone(),
        ..Route::default()
    };
    assert_eq!(next.look(SPEAKERS, &all, 0), 0);
    // Hotbar chooses the television itself.
    let mut r = route();
    assert_eq!(r.look(TV_UID, &all, S), 0);
    // It was changed while a match was starting.
    let mut r = route();
    r.state.mac = "pods".into();
    assert_eq!(r.look(SPEAKERS, &all, S), 0);
}
#[test]
fn after_airpods_are_taken_out_the_television_is_heard() {
    let (tv, with, without) = (
        television().id,
        [mac(), television(), pods()],
        [mac(), television()],
    );
    // macOS may first say that they have gone, or first go back to its speakers.
    let mut r = route();
    assert_eq!(r.look("pods", &with, 10 * S), 0);
    assert_eq!(r.look("pods", &without, 60 * S), 0);
    assert_eq!(r.look(SPEAKERS, &without, 60 * S), tv);
    let mut r = route();
    assert_eq!(r.look("pods", &with, 10 * S), 0);
    assert_eq!(r.look(SPEAKERS, &with, 60 * S), 0);
    assert_eq!(r.look(SPEAKERS, &without, 61 * S), tv);
    // For a moment macOS has nothing at all.
    let mut r = route();
    assert_eq!(r.look("pods", &with, 10 * S), 0);
    assert_eq!(r.look("", &without, 60 * S), 0);
    assert_eq!(r.look(SPEAKERS, &without, 60 * S), tv);
    // Nothing was chosen, and AirPods that macOS did not take are heard while they are there.
    let mut r = route();
    assert_eq!(r.look(SPEAKERS, &with, 0), pods().id);
    assert_eq!(r.look(SPEAKERS, &without, S), tv);
}
#[test]
fn the_sound_goes_with_the_screen_unless_somebody_has_chosen() {
    let (there, tv) = (&[mac(), television()], television().id);
    let mut r = route();
    assert_eq!(r.look(SPEAKERS, there, 0), tv);
    // Halo is moved to the Mac. The television stays connected, on another programme or in standby.
    assert!(r.go_to(None));
    assert_eq!(r.look(SPEAKERS, there, S), 0);
    assert!(!r.go_to(None));
    // The next match is told, and somebody moves it over again.
    let mut next = Route {
        state: r.state,
        ..Route::default()
    };
    assert_eq!(next.look(SPEAKERS, there, 0), 0);
    assert!(next.go_to(TV.map(screen)));
    assert_eq!(next.look(SPEAKERS, there, S), tv);
    // Of two, the one with the picture.
    let two = [mac(), television(), player("dp", "DELL", b"dprt")];
    assert!(next.go_to(Some(screen("DELL"))));
    assert_eq!(next.look(SPEAKERS, &two, 2 * S), 4);
    // Whoever has chosen something hears that on every screen.
    let mut r = route();
    assert_eq!(r.look("usb", there, S), 0);
    r.go_to(None);
    r.go_to(TV.map(screen));
    assert_eq!(r.look("usb", there, 2 * S), 0);
}
#[test]
fn bluetooth_headphones_get_more_time_to_begin() {
    for way in [b"blue", b"blea"] {
        assert_eq!(patience(*way), 6 * S);
    }
    // Whoever waits for the television or a cable hears nothing meanwhile.
    for way in [b"hdmi", b"dprt", b"bltn", b"usb "] {
        assert_eq!(patience(*way), 3 * S);
    }
}
#[test]
fn a_television_that_does_not_play_gives_way_until_it_comes_back() {
    let mut r = route();
    let there = [mac(), television()];
    assert_eq!(r.look(SPEAKERS, &there, 0), television().id);
    r.refused.push(television().id);
    assert_eq!(r.look(SPEAKERS, &there, 3 * S), 0);
    // Its sound goes for a moment and comes back. To macOS that is a new device.
    assert_eq!(r.look(SPEAKERS, &[mac()], 100 * S), 0);
    let back = Player {
        id: 99,
        ..television()
    };
    assert_eq!(r.look(SPEAKERS, &[mac(), back], 101 * S), 99);
    // Headphones that do not play: then the television.
    let mut r = route();
    r.refused.push(pods().id);
    let all = [mac(), pods(), television()];
    assert_eq!(r.look(SPEAKERS, &all, 0), television().id);
}
/// A monitor without speakers takes the sound all the same, and nothing is heard. macOS does not know.
#[test]
fn a_screen_without_speakers_leaves_nobody_in_silence() {
    // The app is on a projector, and the only output on a cable is another screen's.
    let there = [mac(), television()];
    assert_eq!(chosen(SPEAKERS, &there, Some("Projector")), None);
    // It is the screen's own output, so Halo tries it, whoever chose what on the Mac, until the player says otherwise.
    let (tv, own) = (television().id, mac().id);
    let mut r = route();
    assert_eq!(r.look(SPEAKERS, &there, 0), tv);
    assert!(r.set_speakers(true) && !r.set_speakers(true));
    assert_eq!(r.look(SPEAKERS, &there, S), 0);
    assert_eq!(r.look(TV_UID, &there, 2 * S), own);
    // The match is told. Headphones are heard all the same, chosen on the Mac or only connected.
    let with = [mac(), television(), pods()];
    let mut next = Route {
        state: r.state.clone(),
        ..Route::default()
    };
    assert_eq!(next.look(TV_UID, &there, 0), own);
    assert_eq!(next.look(TV_UID, &with, S), pods().id);
    assert_eq!(next.look("pods", &with, 2 * S), 0);
    // And back to the screen.
    let mut r = route();
    r.set_speakers(true);
    assert_eq!(r.look(SPEAKERS, &there, 0), 0);
    assert!(r.set_speakers(false));
    assert_eq!(r.look(SPEAKERS, &there, S), tv);
}
/// Asks this Mac, and plays and changes nothing.
#[test]
fn the_macs_own_devices_can_be_read() {
    let there = players();
    assert!(there.iter().all(|p| p.id != 0 && !p.uid.is_empty()));
    let (name, uid) = current();
    let same = |p: &&Player| p.uid == uid;
    if let Some(now) = there.iter().find(same) {
        assert_eq!(now.name, name);
    }
    assert_eq!((wanted(), state()), (0, None));
}
