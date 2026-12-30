//! Controllers that come back or are new: the guide that connects them, used with a controller alone.
use super::*;

/// The whole app but for its window: the desk, with what hn-input would tell it.
struct Evening {
    desk: Desk,
    there: Vec<DeviceStatus>,
    pressed: u16,
    heard: Heard,
    bluetooth: Bluetooth,
    asked: Vec<Effect>,
    now: f64,
    _scratch: Scratch,
}
impl Evening {
    fn new(name: &str, set_up: bool, classic: bool) -> Self {
        let scratch = Scratch::new(name);
        let places = scratch.places();
        if set_up {
            let plan = MatchPlan::from_memory(data(), places.recall().0, places.creations());
            places.remember(&plan, true).unwrap();
        }
        let mut desk = Desk::new(data(), places, SCREEN, 0.);
        desk.line(&Report::WarmUp.to_line(), 0.).unwrap();
        desk.line(&Report::Ready.to_line(), 0.).unwrap();
        desk.front.menu().unwrap().connecting = Connecting::new(classic);
        Self {
            desk,
            there: vec![],
            pressed: 0,
            heard: Heard::default(),
            bluetooth: Bluetooth::On,
            asked: vec![],
            now: 0.,
            _scratch: scratch,
        }
    }
    fn step(&mut self) {
        self.now += 0.1;
        let held = self.pressed;
        let pads = self.there.iter().filter_map(|d| {
            let mut pad = device(d.player?, d.kind);
            pad.pad.buttons = held;
            Some(pad)
        });
        let pads: Vec<_> = pads.collect();
        self.desk.pads(&pads, self.now);
        self.desk.air(self.heard.clone());
        self.desk.controllers(self.there.clone(), self.bluetooth);
        for outcome in self.desk.take_outcomes() {
            if let Outcome::Controllers(effect) = outcome {
                self.asked.push(effect)
            }
        }
    }
    fn wait(&mut self, seconds: f64) {
        let end = self.now + seconds;
        while self.now < end {
            self.step()
        }
    }
    /// It connects. Its place comes with it, as hn-input gives it.
    fn arrives(&mut self, n: u64, kind: Pad) {
        self.there.push(DeviceStatus {
            id: DeviceId::made_up(n),
            name: kind.name().into(),
            kind,
            transport: Transport::Bluetooth,
            ids: vec![n.to_string()],
            player: Some(self.there.len()),
            ..DeviceStatus::made_up()
        });
        self.wait(0.5);
    }
    /// A press on every controller that is there: there is only one.
    fn press(&mut self) {
        let last = self.there.last_mut().unwrap();
        last.presses += 1;
        self.pressed = device(0, last.kind).confirm();
        self.wait(0.2);
        self.pressed = 0;
        self.wait(0.2);
    }
    fn page(&self) -> P {
        self.desk.front.room().page
    }
    fn status(&self) -> String {
        let room = self.desk.front.room();
        room.connecting.status(room.now)
    }
    fn stage(&self) -> Stage {
        self.desk.front.room().connecting.guide.stage().clone()
    }
    fn pairs(&self) -> usize {
        let pairs = |e: &&Effect| matches!(e, Effect::Pair(_));
        self.asked.iter().filter(pairs).count()
    }
}
fn caller(n: u64, kind: Pad) -> Caller {
    Caller {
        spot: Spot::new(n),
        kind,
        known: false,
    }
}

/// Every evening: the app opens, nobody has a controller on, and somebody presses the button of theirs.
#[test]
fn one_that_is_known_comes_back_at_the_press_of_its_button() {
    for kind in kinds() {
        let mut e = Evening::new(&format!("back-{kind:?}"), true, false);
        e.wait(6.);
        assert_eq!(e.page(), P::Connect, "{kind:?}: the page opens by itself");
        assert!(e.asked.contains(&Effect::Listen));
        e.arrives(1, kind);
        assert!(matches!(e.stage(), Stage::Found { .. }), "{kind:?}");
        let expected = if kind.is_sideways() {
            P::Connect
        } else {
            P::Lobby
        };
        assert_eq!(e.page(), expected, "{kind:?} before joining");
        let room = e.desk.front.room();
        assert!(room.party.seats.is_empty());
        assert_eq!(room.waiting_pads().len(), 1);
        e.press();
        assert_eq!(e.page(), expected, "{kind:?} at the press");
        assert_eq!(e.desk.front.room().party.seats.len(), 1);
        e.wait(4.);
        // Half a pair cannot play, so the page stays for the other half.
        let half = kind.is_sideways();
        assert_eq!(
            e.page(),
            if half { P::Connect } else { P::Lobby },
            "{kind:?}"
        );
        if half {
            e.there[0].kind = match kind {
                Pad::JoyConLeft | Pad::JoyConRight => Pad::JoyCons,
                _ => Pad::JoyCons2,
            };
            e.wait(4.);
            assert_eq!(e.page(), P::Lobby, "{kind:?}: the pair");
        }
        assert_eq!(e.pairs(), 0);
        assert!(!e.asked.contains(&Effect::StopLooking));
    }
}

/// A new one, with no other controller in the house: what the app pairs it pairs by itself, and for the rest the way that
/// is left stands on the page.
#[test]
fn a_new_controller_is_connected_without_the_mac_or_its_page_says_what_to_do() {
    for (kind, classic, ours) in [
        (Pad::Switch2Pro, false, true),
        (Pad::JoyCon2Left, false, true),
        (Pad::GameCube, false, true),
        (Pad::DualSense, false, false),
        (Pad::SwitchPro, false, false),
        (Pad::DualSense, true, true),
        (Pad::SwitchPro, true, true),
        (Pad::JoyConRight, true, true),
    ] {
        let label = format!("new-{kind:?}-{classic}");
        let mut e = Evening::new(&label, true, classic);
        e.wait(6.);
        e.heard.callers = vec![caller(7, kind)];
        e.wait(2.);
        assert_eq!(e.status().contains(kind.name()), ours, "{}", e.status());
        e.wait(10.);
        assert_eq!(e.pairs(), usize::from(ours), "{label}");
        if ours {
            e.heard = Heard {
                pair: Pair::Made,
                ..Heard::default()
            };
            e.arrives(1, kind);
            e.press();
            assert_eq!(e.desk.front.room().party.seats.len(), 1, "{label}");
        } else {
            let guide = Method::of(kind).guide_for(classic);
            assert!(!guide.brief.to_lowercase().contains("settings"));
        }
    }
}

#[test]
fn a_pairing_that_fails_ends_at_the_way_that_is_left() {
    for kind in [Pad::DualSense, Pad::Switch2Pro] {
        let mut e = Evening::new(&format!("fails-{kind:?}"), true, true);
        e.desk.press(Z::Connect);
        e.heard.callers = vec![caller(7, kind)];
        e.wait(10.);
        assert_eq!(e.pairs(), 1);
        e.heard.pair = Pair::Busy;
        e.wait(31.);
        assert!(
            e.status()
                == if kind == Pad::DualSense {
                    "Couldn’t connect · Unplug, then hold PS until off"
                } else {
                    "Couldn’t connect · Turn it off or plug in"
                },
            "{}",
            e.status()
        );
        let steps = Stage::Connect {
            method: Method::of(kind),
            late: false,
        };
        assert_eq!(e.stage(), steps);
        let has = |e: &Evening, zone| e.desk.front.room().actions().contains(&zone);
        assert!(!e.status().to_lowercase().contains("settings"));
        // It is still calling. No clock tries again, but a person can.
        e.wait(120.);
        assert_eq!(e.pairs(), 1);
        assert!(has(&e, Z::Caller(Spot::new(7))));
        e.desk.press(Z::Caller(Spot::new(7)));
        e.wait(0.5);
        assert_eq!(e.pairs(), 2);
    }
}

/// Halo's lobby stays open behind Safari, and somebody next door pairs their new controller with a console.
#[test]
fn behind_another_app_a_strangers_controller_is_left_alone() {
    // The page does not even open there.
    let mut e = Evening::new("behind-lobby", true, false);
    e.desk.set_in_front(false);
    e.heard.callers = vec![caller(7, Pad::Switch2Pro)];
    e.wait(600.);
    assert_eq!((e.page(), e.asked.len()), (P::Lobby, 0));
    // It was open already, and the name was on it for six seconds.
    for classic in [false, true] {
        let mut e = Evening::new(&format!("behind-page-{classic}"), true, classic);
        e.wait(6.);
        assert_eq!(e.page(), P::Connect);
        e.heard.callers = vec![caller(7, Pad::Switch2Pro)];
        e.wait(6.);
        e.asked.clear();
        e.desk.set_in_front(false);
        e.wait(600.);
        let stops = e.asked.iter().filter(|a| **a == Effect::StopLooking);
        assert_eq!((e.pairs(), stops.count()), (0, 1), "{:?}", e.asked);
        assert!(!e.asked.contains(&Effect::Listen));
        // Back in front it listens again, and names it anew.
        e.asked.clear();
        e.desk.set_in_front(true);
        e.wait(6.);
        assert_eq!(e.asked[0], Effect::Listen);
        assert_eq!(e.pairs(), 0);
        e.wait(4.);
        assert_eq!(e.pairs(), 1);
        // The listener stops on loss of focus, even in the middle.
        e.asked.clear();
        e.desk.set_in_front(false);
        e.heard.pair = Pair::Busy;
        e.wait(10.);
        assert_eq!(e.asked, [Effect::StopLooking]);
    }
}

/// Player 1 holds a controller and says yes for the friend's.
#[test]
fn the_friends_controller_is_chosen_with_the_stick() {
    let mut e = Evening::new("friend", true, false);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(2.);
    e.desk.press(Z::Seat(1));
    assert_eq!(e.page(), P::Connect);
    let before = e.desk.front.room().current();
    e.heard.callers = vec![caller(7, Pad::Switch2Pro), caller(8, Pad::GameCube)];
    e.wait(20.);
    // What A does has not changed under anybody's thumb.
    assert_eq!((e.pairs(), e.desk.front.room().current()), (0, before));
    for zone in [Z::Caller(Spot::new(8)), Z::Caller(Spot::new(7))] {
        let mut left = 12;
        while e.desk.front.room().current() != Some(zone) {
            e.desk.front.menu().unwrap().move_by(0, -1);
            left -= 1;
            assert!(left > 0, "{zone:?} cannot be reached");
        }
    }
    e.press();
    e.wait(0.5);
    assert!(e.asked.contains(&Effect::Pair(Spot::new(7))));
}

/// Two of the same kind call in turn, and one is let go of in the moment of the press.
#[test]
fn only_the_controller_on_the_button_is_paired() {
    let mut e = Evening::new("same-kind", true, false);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(2.);
    e.desk.press(Z::Connect);
    let (first, second) = (caller(7, Pad::Switch2Pro), caller(8, Pad::Switch2Pro));
    e.heard.callers = vec![first.clone(), second.clone()];
    e.wait(1.);
    let gold = Z::Caller(Spot::new(8));
    let room = e.desk.front.menu().unwrap();
    room.cursor = room.actions().iter().position(|z| *z == gold).unwrap();
    // The row turns round. The gold stays with the controller.
    e.heard.callers.reverse();
    e.wait(0.5);
    assert_eq!(e.desk.front.room().current(), Some(gold));
    // It goes. Neither the press that comes with that nor a late click takes the other one.
    e.heard.callers = vec![first];
    e.press();
    e.desk.press(gold);
    e.wait(0.5);
    assert_eq!(e.pairs(), 0);
    let room = e.desk.front.room();
    assert!(room.notice.contains("Stopped connecting") && room.now < room.notice_until);
    // It is back, and chosen again.
    e.heard.callers.push(second);
    e.wait(1.);
    e.desk.press(gold);
    e.wait(0.5);
    assert!(e.asked.contains(&Effect::Pair(Spot::new(8))));
}

/// The retry action must not move focus from the selected tab.
#[test]
fn a_line_that_turns_up_does_not_change_what_a_does() {
    let mut e = Evening::new("line", true, true);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(2.);
    e.desk.press(Z::Connect);
    let at = Method::ALL.iter().position(|m| *m == Method::Xbox);
    e.desk.press(Z::Method(at.unwrap()));
    let room = e.desk.front.menu().unwrap();
    let actions = room.actions();
    assert!(!actions.contains(&Z::RetryXbox));
    room.cursor = actions.iter().position(|z| *z == Z::Method(1)).unwrap();
    e.wait(50.);
    let room = e.desk.front.room();
    assert!(room.actions().contains(&Z::RetryXbox));
    assert_eq!(room.current(), Some(Z::Method(1)));
}

/// A match that began now would wait behind macOS's question, and nobody could stop it.
#[test]
fn no_match_starts_while_macos_asks_about_bluetooth() {
    let mut e = Evening::new("play-asking", true, false);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(2.);
    for (bluetooth, starts) in [(Bluetooth::Asking, false), (Bluetooth::Denied, true)] {
        e.bluetooth = bluetooth;
        e.wait(0.5);
        e.desk.press(Z::Play);
        let all = e.desk.take_outcomes();
        let launched = all.iter().any(|o| matches!(o, Outcome::Launch(_)));
        assert_eq!(launched, starts, "{bluetooth:?}");
        let room = e.desk.front.room();
        let says = room.now < room.notice_until && room.notice.contains("Click Allow");
        assert_eq!(says, !starts, "{bluetooth:?}");
        assert_eq!(room.page, P::Lobby);
    }
    // One that comes while the match opens is named, and gone again when it is answered.
    let room = e.desk.front.menu().unwrap();
    (room.in_game, room.busy_text) = (true, "Loading…".into());
    for (on, words) in [(true, "Answer the popup on Mac."), (false, "Loading…")] {
        e.desk.question_over_loading(on);
        assert!(e.desk.front.room().busy_text.contains(words));
        assert!(e.desk.take_changed());
        e.desk.question_over_loading(on);
        assert!(!e.desk.take_changed(), "painted only when it changes");
    }
}

/// The first start, and the first one after a new version: one click on macOS's question, and nothing else.
#[test]
fn the_only_click_is_the_one_that_macos_insists_on() {
    for set_up in [false, true] {
        let mut e = Evening::new(&format!("first-{set_up}"), set_up, false);
        e.bluetooth = Bluetooth::Unknown;
        e.wait(1.);
        assert_eq!(e.page(), P::Setup);
        e.wait(5.);
        assert_eq!(e.asked, [Effect::Listen]);
        e.bluetooth = Bluetooth::Asking;
        e.wait(60.);
        assert_eq!(e.page(), P::Setup);
        e.bluetooth = Bluetooth::On;
        e.wait(10.);
        assert_eq!(e.page(), P::Connect);
        e.arrives(1, Pad::DualSense);
        e.press();
        e.wait(4.);
        assert_eq!(e.page(), P::Lobby);
    }
    // A run for a check asks nothing.
    let mut e = Evening::new("first-check", false, false);
    e.bluetooth = Bluetooth::Unknown;
    e.desk.never_ask();
    e.wait(60.);
    assert_eq!((e.page(), e.asked.len()), (P::Setup, 0));
}

#[test]
fn joined_wireless_controllers_are_remembered() {
    let mut e = Evening::new("known", true, false);
    e.arrives(1, Pad::Switch2Pro);
    e.press();
    e.wait(2.);
    e.desk.press(Z::Connect);
    // It is remembered for the next evening, in a file of its own.
    assert_eq!(e.desk.places.remembered()[0].kind, Pad::Switch2Pro.name());
}

/// Before the menu is there too.
#[test]
fn whoever_does_not_want_to_wait_quits_by_controller() {
    let scratch = Scratch::new("quit-early");
    let mut desk = Desk::new(data(), scratch.places(), SCREEN, 0.);
    for (i, kind) in kinds().into_iter().enumerate() {
        let start = i as f64 * 10. + 1.;
        let mut pad = device(0, kind);
        desk.pads(std::slice::from_ref(&pad), start);
        pad.pad.buttons = pad.cancel();
        desk.pads(std::slice::from_ref(&pad), start + 0.1);
        desk.pads(std::slice::from_ref(&pad), start + 0.5);
        assert!(desk.quit_fraction() > 0.3 && desk.take_outcomes().is_empty());
        desk.pads(std::slice::from_ref(&pad), start + 1.);
        assert_eq!(desk.take_outcomes(), [Outcome::Quit], "{}", kind.name());
    }
}

#[test]
fn xbox_stays_here_times_out_and_can_try_again() {
    let mut e = Evening::new("xbox-local", true, true);
    e.wait(6.);
    let at = Method::ALL.iter().position(|m| *m == Method::Xbox).unwrap();
    e.desk.press(Z::Method(at));
    e.wait(29.);
    assert!(!e.desk.front.room().actions().contains(&Z::RetryXbox));
    e.wait(2.);
    assert!(e.desk.front.room().actions().contains(&Z::RetryXbox));
    assert_eq!(e.status(), hn_input::words::XBOX_FAILED);
    e.desk.press(Z::RetryXbox);
    e.step();
    assert_eq!(
        e.asked
            .iter()
            .filter(|a| **a == Effect::Wireless(true))
            .count(),
        2
    );
    e.arrives(1, Pad::Xbox);
    assert!(matches!(e.stage(), Stage::Found { .. }));
    e.press();
    e.wait(4.);
    assert_eq!(e.page(), P::Lobby);
}
#[test]
fn a_joined_player_can_add_two_controllers_and_play_during_pairing() {
    let mut e = Evening::new("in-lobby", true, true);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(4.);
    assert_eq!(e.page(), P::Lobby);
    e.heard.callers = vec![caller(7, Pad::DualSense), caller(8, Pad::SwitchPro)];
    e.wait(0.5);
    assert_eq!(e.pairs(), 1);
    assert_eq!(e.desk.front.room().party.seats.len(), 1);
    e.heard.pair = Pair::Made;
    e.heard.callers.remove(0);
    e.arrives(2, Pad::DualSense);
    assert_eq!(e.pairs(), 2);
    e.heard.pair = Pair::Busy;
    e.desk.press(Z::Play);
    let outcomes = e.desk.take_outcomes();
    let stop = outcomes
        .iter()
        .position(|o| *o == Outcome::Controllers(Effect::StopLooking))
        .unwrap();
    let play = outcomes
        .iter()
        .position(|o| matches!(o, Outcome::Launch(_)))
        .unwrap();
    assert!(stop < play);
    e.asked.clear();
    e.wait(3.);
    assert!(e.asked.is_empty());
}
#[test]
fn the_return_waits_for_the_other_controller_even_after_the_greeting_ends() {
    let mut e = Evening::new("overlapping-pairing", true, true);
    e.wait(1.);
    e.desk.press(Z::Connect);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.heard.callers = vec![caller(7, Pad::DualSense)];
    e.wait(0.5);
    assert_eq!(e.pairs(), 1);
    e.heard.pair = Pair::Busy;
    e.wait(3.);
    assert_eq!(e.page(), P::Connect);
    e.heard.callers.clear();
    // Pair::Made still waits for the HID reader until PATIENCE expires.
    // No new arrival starts a second greeting in this case.
    e.heard.pair = Pair::Made;
    e.wait(hn_input::finding::PATIENCE.as_secs_f64());
    assert_eq!(e.page(), P::Lobby);
}

#[test]
fn a_connected_pad_returns_after_the_greeting_but_not_during_a_bluetooth_question() {
    let mut by_hand = Evening::new("asked-for-guide", true, false);
    by_hand.wait(1.);
    by_hand.desk.press(Z::Connect);
    by_hand.arrives(1, Pad::Xbox);
    assert_eq!(by_hand.page(), P::Connect);
    by_hand.press();
    by_hand.wait(1.);
    assert_eq!(by_hand.page(), P::Connect);
    by_hand.wait(2.);
    assert_eq!(by_hand.page(), P::Lobby);

    let mut moved = Evening::new("move-during-welcome", true, false);
    moved.arrives(1, Pad::Xbox);
    moved.press();
    moved.desk.press(Z::Connect);
    moved.arrives(2, Pad::DualSense);
    moved
        .desk
        .front
        .menu()
        .unwrap()
        .accept([hn_menu::InputAction::Move(1, 0)]);
    moved.wait(4.);
    assert_eq!(moved.page(), P::Connect);
    assert_eq!(moved.stage(), Stage::Choose);

    let mut asked = Evening::new("asking-when-found", true, false);
    asked.wait(5.);
    asked.bluetooth = Bluetooth::Asking;
    asked.arrives(1, Pad::DualSense);
    assert_eq!(asked.page(), P::Connect);
    asked.bluetooth = Bluetooth::On;
    asked.step();
    assert_eq!(asked.page(), P::Lobby);
    assert!(asked.desk.front.room().party.seats.is_empty());
}

#[test]
fn no_radio_off_or_refused_or_during_a_scripted_run() {
    for state in [
        Bluetooth::Off,
        Bluetooth::Denied,
        Bluetooth::NotPossible,
        Bluetooth::On,
    ] {
        let mut e = Evening::new(&format!("refused-{state:?}"), true, true);
        if state == Bluetooth::On {
            e.desk.never_ask();
        }
        e.bluetooth = state;
        e.heard.callers.push(caller(5, Pad::DualSense));
        e.wait(35.);
        assert!(e.asked.is_empty());
        assert_eq!(e.page(), P::Lobby);
        e.arrives(1, Pad::Xbox);
        e.press();
        assert_eq!(e.desk.front.room().party.seats.len(), 1);
    }
}
#[test]
fn right_stick_opens_add_controller_and_a_known_pad_does_not_pair() {
    let mut e = Evening::new("add", true, true);
    e.arrives(1, Pad::Xbox);
    e.press();
    e.wait(1.);
    e.pressed = hn_menu::Control::RIGHT_CLICK;
    e.step();
    e.pressed = 0;
    assert_eq!(e.page(), P::Connect);
    let mut known = caller(3, Pad::DualSense);
    known.known = true;
    e.heard.callers.push(known);
    e.wait(4.);
    e.arrives(2, Pad::DualSense);
    assert_eq!(e.pairs(), 0);
    assert!(matches!(
        e.stage(),
        Stage::Found {
            kind: Pad::DualSense,
            ..
        }
    ));
}

#[test]
fn a_search_start_lost_between_foreground_reports_is_retried() {
    use hn_input::finding::Discovery;
    let mut e = Evening::new("delayed-front", true, true);
    e.arrives(1, Pad::DualSense);
    e.press();
    let wanted = e.desk.front.room().discovery().unwrap();
    assert!(wanted.classic);
    let missed = Some(Discovery {
        classic: false,
        ..wanted
    });
    assert_eq!(wanted.reconcile(missed, false), [Effect::StopLooking]);
    assert_eq!(wanted.reconcile(missed, true), [Effect::Search]);
    assert!(wanted.reconcile(Some(wanted), true).is_empty());
    e.desk.set_in_front(false);
    assert!(e.desk.front.room().discovery().is_none());
}

#[test]
fn a_new_reader_can_resume_the_same_lobby_without_changing_pages() {
    let mut e = Evening::new("fresh-reader", true, true);
    e.arrives(1, Pad::DualSense);
    e.press();
    let wanted = e.desk.front.room().discovery().unwrap();
    assert!(wanted.reconcile(None, false).is_empty());
    assert_eq!(
        wanted.reconcile(None, true),
        [Effect::Listen, Effect::Search, Effect::Wireless(true)]
    );
    e.wait(4.);
    let still = e.desk.front.room().discovery().unwrap();
    assert_eq!(
        still.reconcile(None, true),
        [Effect::Listen, Effect::Search]
    );
    e.desk.front.menu().unwrap().in_game = true;
    assert!(e.desk.front.room().discovery().is_none());
}

#[test]
fn browsing_finishes_only_the_controller_already_pairing() {
    for page in [P::More, P::Settings, P::Chooser(MatchField::Map)] {
        let mut e = Evening::new(&format!("pair-browse-{page:?}"), true, true);
        e.arrives(1, Pad::Xbox);
        e.press();
        e.heard.callers.push(caller(7, Pad::DualSense));
        e.wait(0.5);
        assert_eq!(e.pairs(), 1);
        e.asked.clear();
        e.heard.pair = Pair::Busy;
        let room = e.desk.front.menu().unwrap();
        let page = if matches!(page, P::Chooser(_)) {
            P::Chooser(room.plan.map_field())
        } else {
            page
        };
        room.open(page);
        e.wait(0.5);
        assert!(e.asked.is_empty(), "{page:?} {:?}", e.asked);
        assert_eq!(
            e.desk.front.room().connecting.finder.active(),
            Some(Spot::new(7))
        );
        e.heard.pair = Pair::Made;
        e.heard.callers = vec![caller(8, Pad::SwitchPro)];
        e.arrives(2, Pad::DualSense);
        assert_eq!(e.asked, [Effect::StopLooking], "{page:?}");
        assert_eq!(e.page(), page);
        assert_eq!(e.desk.front.room().waiting_pads().len(), 1);
        assert!(e.desk.front.room().discovery().is_none());
    }
}
