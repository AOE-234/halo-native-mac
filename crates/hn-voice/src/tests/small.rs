//! Names, the player of states, the ring, and the calls into macOS as far as they can be looked at without making them.
use super::all;
use crate::{CHOICES, LETTERS, Listen, Played, State, Why, mac, names::choices, session::Hearing};
use std::sync::atomic::Ordering::*;

#[track_caller]
fn becomes(heard: &[&str], hints: &[&str], names: &[&str]) {
    assert_eq!(choices(&all(heard), &all(hints)), names);
}
#[test]
fn names_as_the_keyboard_can_write_them() {
    becomes(
        &["ali.", "Ali", "ALI", "Allie", "Aly", "Ali"],
        &[],
        &["Ali", "Allie", "Aly"],
    );
    becomes(&["Alexander", "alexandra"], &[], &["Alexande", "Alexandr"]);
    becomes(
        &["Big Boss 7", "a l i", "A. L. I."],
        &[],
        &["Big Boss", "Ali"],
    );
    becomes(
        &["José", "Zoë!", "D’Arcy", "Anne-Marie", "Mary-Ann"],
        &[],
        &["Jose", "Zoe", "D'Arcy"],
    );
    // Cut in the middle of a gap.
    becomes(
        &["Captain-Jack", "Charlie-", "Annabel Lee"],
        &[],
        &["Captain", "Charlie", "Annabel"],
    );
    becomes(&["", " . ", "李", "'", "-"], &[], &[]);
    let long = choices(&all(&["Christopher Robin", "x", "y", "z"]), &[]);
    assert!(long.len() == CHOICES && long[0].len() == LETTERS);
}
#[test]
fn a_name_used_before_comes_first() {
    becomes(
        &["Allie", "Aly", "Ali"],
        &["Sam", "Ali"],
        &["Ali", "Allie", "Aly"],
    );
    becomes(&["Max", "mcfly"], &["McFly"], &["McFly", "Max"]);
    becomes(&["Alexander"], &["Alexande"], &["Alexande"]);
}

fn play(voice: &mut dyn Listen, from: f64) -> Vec<State> {
    let mut states = Vec::new();
    for turn in 0..600 {
        let state = voice.look(from + f64::from(turn) / 60.0);
        if states.last().map(std::mem::discriminant) != Some(std::mem::discriminant(&state)) {
            states.push(state);
        }
    }
    states
}
#[test]
fn the_player_plays_every_state_and_each_end_once() {
    let mut voice = Played::says(&["Ali", "Allie"]).asked_first();
    assert_eq!(voice.look(0.0), State::Off);
    for from in [5.0, 50.0] {
        voice.start(&[]);
        voice.start(&[]);
        assert!(voice.is_on());
        let states = play(&mut voice, from);
        let [
            State::Asking,
            State::Opening,
            State::Listening { .. },
            State::Thinking,
            heard,
            State::Off,
        ] = &states[..]
        else {
            panic!("{states:?}")
        };
        assert_eq!(*heard, State::Heard(all(&["Ali", "Allie"])));
        assert!(!voice.is_on());
    }
    let mut refused = Played::ends(State::Cannot(Why::Microphone));
    refused.start(&[]);
    let states = play(&mut refused, 0.0);
    assert_eq!(
        states,
        [State::Opening, State::Cannot(Why::Microphone), State::Off]
    );
    for (name, state) in Played::every_state() {
        let mut still = Played::still(state.clone());
        still.start(&[]);
        assert_eq!(still.look(1.0), state, "{name}");
    }
}
#[test]
fn the_player_minds_stop_and_cancel() {
    let mut voice = Played::says(&["Ali"]);
    voice.start(&[]);
    voice.look(0.0);
    assert!(matches!(voice.look(0.5), State::Listening { .. }));
    voice.stop();
    assert_eq!(voice.look(0.6), State::Thinking);
    voice.cancel();
    assert_eq!(voice.look(0.7), State::Off);
    voice.start(&[]);
    voice.stop();
    assert!(!voice.is_on());
}

#[test]
fn the_ring_keeps_the_order_and_never_waits() {
    let ring = mac::Ring::new();
    ring.open.store(true, Release);
    let mut got = Vec::new();
    std::thread::scope(|s| {
        s.spawn(|| {
            for block in 0..400_u32 {
                ring.put((0..512).map(|i| (block * 512 + i) as f32));
            }
        });
        while got.len() < 400 * 512 {
            ring.take(&mut got);
        }
    });
    assert!(got.iter().enumerate().all(|(i, s)| *s == i as f32));
    // Too much is left out, and there is room again after that.
    ring.put(std::iter::repeat_n(1.0, 2_000_000));
    ring.wipe();
    got.clear();
    ring.put([2.0, 3.0].into_iter());
    ring.take(&mut got);
    assert_eq!(got, [2.0, 3.0]);
}
/// Looks each one up in macOS and compares the types. Makes none of the calls.
#[test]
fn macos_has_every_call_as_it_is_written_here() {
    assert_eq!(mac::wrong_calls(), Vec::<String>::new());
}
/// This test program has no sentences, so the real thing would stop at the first look.
#[test]
fn a_test_program_may_not_ask() {
    assert!(!mac::has_sentences());
}
#[test]
fn errors_of_macos() {
    use mac::failed;
    assert_eq!(failed("kAFAssistantErrorDomain", 1110), Hearing::NoSpeech);
    assert_eq!(
        failed("kLSRErrorDomain", 201),
        Hearing::Failed(Why::NotOnThisMac)
    );
    assert_eq!(
        failed("SFSpeechErrorDomain", 1),
        Hearing::Failed(Why::Broken)
    );
}
