use super::*;

const GAMEPAD: u32 = 0x00_2508;

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}
fn caller(n: u64, kind: Kind, known: bool) -> Caller {
    Caller {
        spot: Spot::new(n),
        kind,
        known,
    }
}
/// A finder with a clock and an ear of its own.
struct Page {
    finder: Finder,
    heard: Heard,
    bluetooth: Bluetooth,
    open: bool,
    seen: bool,
    alone: bool,
    now: u64,
}
impl Page {
    fn new(callers: Vec<Caller>) -> Self {
        Self {
            finder: Finder::new(true),
            heard: Heard {
                callers,
                ..Heard::default()
            },
            bluetooth: Bluetooth::On,
            open: true,
            seen: true,
            alone: true,
            now: 0,
        }
    }
    fn look(&mut self, arrived: Option<Kind>) -> Vec<Effect> {
        self.finder.update(&Look {
            now: at(self.now),
            open: self.open,
            finish_only: false,
            seen: self.seen,
            alone: self.alone,
            bluetooth: self.bluetooth,
            heard: &self.heard,
            arrived,
        })
    }
    /// Everything asked for in this many seconds.
    fn wait(&mut self, seconds: u64) -> Vec<Effect> {
        let mut all = vec![];
        for _ in 0..seconds * 10 {
            self.now += 100;
            all.extend(self.look(None));
        }
        all
    }
    fn say(&self) -> Say {
        self.finder.say(&self.heard, at(self.now))
    }
}
fn pairs(effects: &[Effect]) -> Vec<Spot> {
    let of = |e: &Effect| match e {
        Effect::Pair(spot) => Some(*spot),
        _ => None,
    };
    effects.iter().filter_map(of).collect()
}

/// Names and classes as the makers give them. Only what says controller twice may ever be paired.
#[test]
fn a_neighbours_headphones_and_keyboard_are_impossible() {
    for (name, class, kind) in [
        ("Wireless Controller", GAMEPAD, Kind::DualShock4),
        ("DualSense Wireless Controller", GAMEPAD, Kind::DualSense),
        ("Pro Controller", GAMEPAD, Kind::SwitchPro),
        ("Joy-Con (L)", GAMEPAD, Kind::JoyConLeft),
        ("Joy-Con (R)", GAMEPAD, Kind::JoyConRight),
        ("Xbox Wireless Controller", 0x00_0508, Kind::Xbox),
        ("8BitDo SN30 Pro", GAMEPAD, Kind::Generic),
    ] {
        assert_eq!(controller(name, class), Some(kind), "{name}");
    }
    for (name, class) in [
        ("AirPods Pro", 0x24_0418),
        ("WH-1000XM5", 0x24_0404),
        ("Magic Keyboard", 0x00_2540),
        ("Magic Mouse", 0x00_2580),
        ("Someone’s iPhone", 0x7a_020c),
        ("Nintendo RVL-CNT-01", 0x00_2504),
        ("Fire TV remote", 0x00_250c),
        ("", GAMEPAD),
        ("Something new", GAMEPAD),
        // One of the two is not enough.
        ("Pro Controller", 0x24_0404),
        ("Pro Controller", 0x00_2540),
        ("Wireless Controller", 0x00_2548),
        ("Wireless Controller", 0),
    ] {
        assert_eq!(controller(name, class), None, "{name} {class:#x}");
        let mut rounds = Rounds::default();
        rounds.hear(Spot::new(1), name, class, false);
        assert!(rounds.callers().is_empty());
    }
    // The Mac's own list may have forgotten a class. It is only read.
    assert_eq!(
        listed_controller("Pro Controller", 0),
        Some(Kind::SwitchPro)
    );
    assert_eq!(listed_controller("AirPods Pro", 0), None);
}

#[test]
fn whoever_lets_go_of_the_button_stops_calling() {
    let mut rounds = Rounds::default();
    rounds.begin();
    rounds.hear(Spot::new(1), "Pro Controller", GAMEPAD, false);
    rounds.hear(Spot::new(1), "Pro Controller", GAMEPAD, false);
    assert_eq!(rounds.callers(), [caller(1, Kind::SwitchPro, false)]);
    // The next round has begun, and it may still be heard in it.
    rounds.begin();
    assert_eq!(rounds.callers().len(), 1);
    rounds.begin();
    assert!(rounds.callers().is_empty());
}

#[test]
fn whoever_was_paired_is_not_found_once_more() {
    let mut rounds = Rounds::default();
    rounds.begin();
    rounds.hear(Spot::new(1), "Pro Controller", GAMEPAD, false);
    rounds.begin();
    rounds.hear(Spot::new(2), "Pro Controller", GAMEPAD, false);
    rounds.paired(Spot::new(1));
    assert_eq!(rounds.callers(), [caller(2, Kind::SwitchPro, false)]);
}

/// The page is open behind another app, and a neighbour pairs theirs with a console.
#[test]
fn nothing_begins_where_nobody_can_read_the_name() {
    let mut page = Page::new(vec![caller(7, Kind::Switch2Pro, false)]);
    page.look(None);
    page.wait(6);
    // Two seconds before it would be paired, somebody goes to another app.
    page.seen = false;
    assert_eq!(page.wait(600), [Effect::StopSearch]);
    page.seen = true;
    assert_eq!(page.wait(6), [Effect::Search], "it is named anew");
    assert_eq!(pairs(&page.wait(3)), [Spot::new(7)]);
    page.seen = false;
    page.heard.pair = Pair::Busy;
    assert_eq!(page.wait(20), [Effect::GiveUp]);
    assert_eq!(page.say(), Say::Nothing);
}

#[test]
fn one_new_classic_controller_pairs_as_soon_as_it_is_identified() {
    let mut page = Page::new(vec![]);
    assert_eq!(page.look(None), [Effect::Search]);
    assert_eq!((page.wait(60), page.say()), (vec![], Say::Listening));
    page.heard.callers = vec![caller(7, Kind::DualSense, false)];
    let asked = page.wait(1);
    assert_eq!(asked, [Effect::StopSearch, Effect::Pair(Spot::new(7))]);
    assert_eq!(page.say(), Say::Pairing(Kind::DualSense));
    page.heard.callers.clear();
    page.heard.pair = Pair::Busy;
    assert_eq!(page.wait(3), []);
    page.heard.pair = Pair::Made;
    assert_eq!(page.wait(2), []);
    // It is there: the search goes on for the next one.
    assert_eq!(page.look(Some(Kind::DualSense)), [Effect::Search]);
    assert_eq!(page.say(), Say::Listening);
}

#[test]
fn a_controller_that_is_let_go_of_while_it_is_named_is_left_alone() {
    let mut page = Page::new(vec![caller(7, Kind::Switch2Pro, false)]);
    page.wait(5);
    page.heard.callers.clear();
    assert!(pairs(&page.wait(20)).is_empty());
    // Its time begins anew.
    page.heard.callers = vec![caller(7, Kind::Switch2Pro, false)];
    assert!(pairs(&page.wait(7)).is_empty());
    assert_eq!(pairs(&page.wait(2)), [Spot::new(7)]);
}

#[test]
fn one_that_the_mac_knows_is_never_paired_again() {
    let mut page = Page::new(vec![caller(7, Kind::DualShock4, true)]);
    assert!(pairs(&page.wait(120)).is_empty());
    assert_eq!(page.say(), Say::JustPress(Kind::DualShock4));
    // Not even when somebody asks for it.
    page.finder.choose(Spot::new(7));
    assert!(pairs(&page.wait(120)).is_empty());
}

#[test]
fn two_callers_pair_in_order_even_with_a_player_and_a_failed_first_one() {
    let mut page = Page::new(vec![
        caller(1, Kind::DualSense, false),
        caller(2, Kind::SwitchPro, false),
    ]);
    page.alone = false;
    assert_eq!(pairs(&page.look(None)), [Spot::new(1)]);
    assert_eq!(page.finder.pending(&page.heard).len(), 2);
    page.heard.pair = Pair::Failed;
    assert_eq!(pairs(&page.wait(5)), [Spot::new(2)]);
    page.heard.pair = Pair::Made;
    page.heard.callers.pop();
    page.look(Some(Kind::SwitchPro));
    assert_eq!(
        page.finder.pending(&page.heard),
        [(Spot::new(1), Kind::DualSense, true)]
    );
    assert!(pairs(&page.wait(60)).is_empty());
    page.heard.callers.clear();
    page.wait(5);
    page.heard.callers.push(caller(1, Kind::DualSense, false));
    assert_eq!(pairs(&page.look(None)), [Spot::new(1)]);
}
#[test]
fn a_queued_controller_that_goes_away_is_never_paired() {
    let mut page = Page::new(vec![
        caller(1, Kind::DualSense, false),
        caller(2, Kind::SwitchPro, false),
    ]);
    assert_eq!(pairs(&page.look(None)), [Spot::new(1)]);
    page.heard.callers.clear();
    page.heard.pair = Pair::Made;
    assert!(pairs(&page.look(Some(Kind::DualSense))).is_empty());
    assert!(pairs(&page.wait(60)).is_empty());
}

#[test]
fn after_a_failure_only_a_person_tries_again() {
    // macOS says no, says nothing at all, or pairs it without ever bringing it.
    for (pair, after) in [
        (Pair::Failed, Say::Failed(Kind::SwitchPro)),
        (Pair::Busy, Say::Failed(Kind::SwitchPro)),
        (Pair::Made, Say::JustPress(Kind::SwitchPro)),
    ] {
        let mut page = Page::new(vec![caller(7, Kind::SwitchPro, false)]);
        assert_eq!(pairs(&page.wait(9)).len(), 1);
        page.heard.pair = pair;
        // A no is not believed at once.
        let asked = page.wait(3);
        assert_eq!(page.say(), Say::Pairing(Kind::SwitchPro));
        let asked = [asked, page.wait(28)].concat();
        assert_eq!(asked.contains(&Effect::GiveUp), pair == Pair::Busy);
        // Only what was paired this moment is called, and once.
        let calls = asked.iter().filter(|e| **e == Effect::Call).count();
        assert_eq!(calls, usize::from(pair == Pair::Made));
        assert_eq!(page.say(), after, "{pair:?}");
        // What was made is not broken up again: that would switch it off.
        assert!(pairs(&page.wait(300)).is_empty(), "{pair:?}");
        if pair != Pair::Made {
            page.finder.choose(page.finder.failed().unwrap());
            assert_eq!(pairs(&page.wait(1)), [Spot::new(7)]);
        }
    }
}

/// Whoever holds one can say yes. Then nobody else's is ever taken by a clock.
#[test]
fn with_a_controller_in_somebodys_hands_they_are_asked() {
    let mut page = Page::new(vec![caller(7, Kind::Switch2Pro, false)]);
    page.alone = false;
    assert!(pairs(&page.wait(120)).is_empty());
    assert_eq!(
        page.say(),
        Say::Choose(vec![(Spot::new(7), Kind::Switch2Pro)])
    );
    page.finder.choose(Spot::new(7));
    assert_eq!(pairs(&page.wait(1)), [Spot::new(7)]);
}

/// Both sides of [`PAIRS_CLASSIC`], so that changing it is one line.
#[test]
fn switched_off_only_switch_2_controllers_are_paired() {
    let all = [
        (Kind::DualSense, true),
        (Kind::DualShock4, true),
        (Kind::SwitchPro, true),
        (Kind::JoyConLeft, true),
        (Kind::Xbox, true),
        (Kind::Generic, true),
        (Kind::Switch2Pro, false),
        (Kind::JoyCon2Right, false),
        (Kind::GameCube, false),
    ];
    for (kind, classic) in all {
        for on in [false, true] {
            let mut page = Page::new(vec![caller(7, kind, false)]);
            page.finder = Finder::new(on);
            let mut asked = page.wait(20);
            page.finder.choose(Spot::new(7));
            asked.extend(page.wait(20));
            let taken = !pairs(&asked).is_empty();
            assert_eq!(taken, on || !classic, "{kind:?} {on}");
            // And the radio is not disturbed for nothing.
            let search = [Effect::Search, Effect::StopSearch];
            assert_eq!(asked.iter().any(|e| search.contains(e)), on);
            if !taken {
                assert_eq!(page.say(), Say::Listening);
            }
        }
    }
}

#[test]
fn nothing_is_searched_for_when_the_page_is_closed_or_bluetooth_is_not_there() {
    for bluetooth in [
        Bluetooth::Unknown,
        Bluetooth::Asking,
        Bluetooth::Off,
        Bluetooth::Denied,
        Bluetooth::NotPossible,
    ] {
        let mut page = Page::new(vec![caller(7, Kind::DualSense, false)]);
        page.bluetooth = bluetooth;
        assert_eq!((page.wait(60), page.say()), (vec![], Say::Nothing));
    }
    let mut page = Page::new(vec![caller(7, Kind::DualSense, false)]);
    page.wait(3);
    page.open = false;
    assert_eq!(page.wait(60), [Effect::GiveUp]);
    page.open = true;
    page.finder.choose(Spot::new(7));
    page.wait(10);
    assert_eq!(page.say(), Say::Pairing(Kind::DualSense));
    page.open = false;
    assert_eq!(page.wait(60), [Effect::GiveUp]);
    // Switched off in the middle of it.
    let mut page = Page::new(vec![caller(7, Kind::DualSense, false)]);
    page.wait(10);
    page.bluetooth = Bluetooth::Off;
    assert_eq!(page.wait(60), [Effect::GiveUp]);
    assert_eq!(page.say(), Say::Failed(Kind::DualSense));
    page.bluetooth = Bluetooth::On;
    assert_eq!(page.wait(60), [Effect::Search]);
}

#[test]
fn somebody_elses_controller_that_arrives_ends_no_pairing() {
    let mut page = Page::new(vec![caller(7, Kind::DualSense, false)]);
    page.wait(10);
    assert_eq!(page.look(Some(Kind::Xbox)), []);
    assert_eq!(page.say(), Say::Pairing(Kind::DualSense));
}

#[test]
fn addresses() {
    assert_eq!(
        Spot::of_address("00-00-00-00-01-02"),
        Some(Spot::new(0x102))
    );
    assert_eq!(Spot::of_address("00-00-00-00-00-00"), None);
    assert_eq!(Spot::of_address("01-02"), None);
    assert_eq!(Spot::of_address("01-02-03-04-05-06-07"), None);
    let spot = Spot::of_address("0c-ee-99-00-01-02").unwrap();
    for id in ["0c-ee-99-00-01-02", "0C:EE:99:00:01:02", "0cee99000102"] {
        assert!(spot.is(id), "{id}");
    }
    assert!(!spot.is("0cee99000103") && !spot.is("") && !spot.is("GamePad-1"));
}
