use super::{Fake, all};
use crate::{
    State, Why,
    session::{Allowed, Hearing, Question, Session},
};

const ROOM: f32 = 0.0008;
const VOICE: f32 = 0.02;

/// A session and its clock, 20 ms a turn.
struct Evening {
    mac: Fake,
    session: Session,
    now: f64,
    state: State,
}
impl Evening {
    fn new() -> Self {
        let mac = Fake::new();
        let session = Session::new(Box::new(mac.clone()));
        Self {
            mac,
            session,
            now: 100.0,
            state: State::Off,
        }
    }
    fn start(&mut self) -> &mut Self {
        self.state = self.session.start(self.now, all(&["Sam"]));
        self
    }
    fn stop(&mut self) {
        self.state = self.session.stop(self.now);
    }
    /// So long, or until it is over.
    fn wait(&mut self, seconds: f64) -> &mut Self {
        let until = self.now + seconds;
        while self.now < until - 0.001 && !self.session.is_off() {
            self.now += 0.02;
            self.state = self.session.turn(self.now);
        }
        self
    }
    fn loud(&mut self, loud: impl Into<Option<f32>>) -> &mut Self {
        self.mac.set().loud = loud.into();
        self
    }
    fn hears(&mut self, hearing: Hearing) -> &mut Self {
        self.mac.set().hearings.push_back(hearing);
        self
    }
    fn is_listening(&self) -> bool {
        matches!(self.state, State::Listening { .. })
    }
    /// The microphone is closed in every one of these.
    #[track_caller]
    fn ends(&self, state: State) {
        assert_eq!(self.state, state);
        assert!(self.session.is_off() && !self.mac.set().is_open);
    }
}
fn part(words: &[&str]) -> Hearing {
    Hearing::Part(all(words))
}
fn last(words: &[&str]) -> Hearing {
    Hearing::Last(all(words))
}
fn cannot(why: Why) -> State {
    State::Cannot(why)
}

#[test]
fn one_press_a_name_and_silence_ends_it() {
    let mut e = Evening::new();
    e.start();
    assert_eq!(e.state, State::Opening);
    e.wait(0.5);
    assert!(e.is_listening());
    e.loud(VOICE).wait(0.4);
    let State::Listening { level } = e.state else {
        panic!()
    };
    assert!(level > 0.4, "{level}");
    let silent = e.now;
    e.loud(ROOM).hears(part(&["ali"])).wait(0.7);
    assert!(e.is_listening());
    e.wait(0.14);
    assert_eq!(e.state, State::Thinking);
    assert!(e.now - silent < 0.9);
    assert!(!e.mac.set().is_open && e.mac.set().ended == 1);
    e.hears(last(&["Ali.", "Allie", "ali", "Aly"])).wait(0.1);
    e.ends(State::Heard(all(&["Ali", "Allie", "Aly"])));
    assert_eq!(e.mac.set().hints, ["Sam"]);
    assert!(e.mac.set().asked.is_empty());
}
#[test]
fn the_click_of_the_button_is_not_a_word() {
    let mut e = Evening::new();
    e.start()
        .wait(0.3)
        .loud(0.1)
        .wait(0.06)
        .loud(ROOM)
        .wait(3.0);
    assert!(e.is_listening());
}
#[test]
fn music_in_the_room_does_not_keep_it_open() {
    let mut e = Evening::new();
    e.loud(0.03).start().wait(0.5);
    e.loud(0.08)
        .wait(0.4)
        .loud(0.03)
        .hears(part(&["Ali"]))
        .wait(1.3);
    assert_eq!(e.state, State::Thinking);
}
#[test]
fn six_seconds_at_most() {
    let mut e = Evening::new();
    e.start().loud(VOICE).wait(1.0);
    for word in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
        // Somebody who goes on talking, loudly and then softly.
        let loud = if word < "e" { VOICE } else { 0.2 };
        e.loud(loud).hears(part(&[word])).wait(0.5);
    }
    e.wait(0.1);
    assert_eq!(e.state, State::Thinking);
    e.mac.set().hearings.clear();
    // The last word on it never comes: what was understood on the way counts.
    e.wait(2.0);
    assert!(matches!(e.state, State::Heard(_)));
}
/// Steady noise alone is no reason to stop early, and the first words must not end it because the room was taken for as loud as the voice.
#[test]
fn speaking_from_the_first_moment_or_in_a_loud_room() {
    for loud in [VOICE, 0.005] {
        let mut e = Evening::new();
        e.loud(loud).start().wait(3.0);
        assert!(e.is_listening(), "{loud}");
        e.hears(part(&["Big"])).wait(0.5);
        assert!(e.is_listening(), "{loud}");
        e.hears(part(&["Big Boss"])).wait(0.5);
        assert!(e.is_listening(), "{loud}");
        e.wait(0.9);
        assert_eq!(e.state, State::Thinking);
    }
}
#[test]
fn nobody_says_anything() {
    let mut e = Evening::new();
    e.start().wait(6.1);
    assert_eq!(e.state, State::Thinking);
    e.hears(Hearing::NoSpeech).wait(0.1);
    e.ends(State::Nothing);
    e.start().wait(20.0);
    e.ends(State::Nothing);
    // Only things that no key can write.
    e.start().hears(last(&["…", "！"])).wait(1.0);
    e.ends(State::Nothing);
}
#[test]
fn the_button_again_takes_it() {
    let mut e = Evening::new();
    e.start().wait(0.3).loud(VOICE).wait(0.3).stop();
    assert_eq!(e.state, State::Thinking);
    e.stop();
    e.hears(last(&["Sam"])).wait(0.1);
    e.ends(State::Heard(all(&["Sam"])));
    // Before the microphone is open there is nothing to take.
    e.start().stop();
    e.ends(State::Off);
}
#[test]
fn cancel_forgets_it() {
    let mut e = Evening::new();
    e.start()
        .wait(0.3)
        .loud(VOICE)
        .hears(part(&["Ali"]))
        .wait(0.3);
    e.session.cancel();
    e.state = e.session.turn(e.now);
    e.ends(State::Off);
    e.loud(ROOM)
        .start()
        .wait(6.1)
        .hears(Hearing::NoSpeech)
        .wait(0.1);
    e.ends(State::Nothing);
}
#[test]
fn the_microphone_goes_away() {
    let mut e = Evening::new();
    e.mac.set().microphone = false;
    e.start();
    e.ends(cannot(Why::NoMicrophone));
    assert!(e.mac.set().asked.is_empty() && e.mac.set().opened == 0);

    // In the middle, before a word and after one.
    let mut e = Evening::new();
    e.start().wait(0.5).loud(None).wait(1.2);
    e.ends(cannot(Why::NoMicrophone));
    e.loud(ROOM)
        .start()
        .wait(0.3)
        .loud(VOICE)
        .hears(part(&["Ali"]))
        .wait(0.3);
    e.loud(None).wait(1.2);
    assert_eq!(e.state, State::Thinking);
    e.wait(2.0);
    e.ends(State::Heard(all(&["Ali"])));

    // It opens, but nothing ever comes, or only zeros because the lid is closed.
    let mut e = Evening::new();
    e.loud(None).start().wait(3.2);
    e.ends(cannot(Why::NoMicrophone));
    e.loud(0.0).start().wait(1.7);
    e.ends(cannot(Why::NoMicrophone));
}
#[test]
fn asked_once_with_the_sentence_first() {
    let mut e = Evening::new();
    e.mac.set().allowed = [Allowed::NotAsked; 2];
    e.start().wait(0.9);
    assert_eq!(e.state, State::Asking);
    assert!(e.mac.set().asked.is_empty());
    e.wait(5.0);
    assert_eq!(e.mac.set().asked, [Question::Microphone]);
    e.mac.set().allowed[0] = Allowed::Yes;
    e.wait(5.0);
    assert_eq!(e.state, State::Asking);
    assert_eq!(e.mac.set().asked, [Question::Microphone, Question::Speech]);
    assert_eq!(e.mac.set().opened, 0);
    e.mac.set().allowed[1] = Allowed::Yes;
    e.wait(0.2);
    assert!(e.is_listening());
}
#[test]
fn refused_and_not_answered() {
    for (at, why) in [(0, Why::Microphone), (1, Why::Speech)] {
        // On another day.
        let mut e = Evening::new();
        e.mac.set().allowed[at] = Allowed::No;
        e.start();
        e.ends(cannot(why));
        // Just now.
        e.mac.set().allowed[at] = Allowed::NotAsked;
        e.start().wait(3.0);
        e.mac.set().allowed[at] = Allowed::No;
        e.wait(0.1);
        e.ends(cannot(why));
        // Nobody goes to the Mac for a minute. The question stays there, and is not put twice.
        e.mac.set().allowed[at] = Allowed::NotAsked;
        e.start().wait(60.5);
        assert_eq!(e.state, State::Asking);
        e.wait(1.0);
        e.ends(cannot(why));
        e.start().wait(5.0);
        assert_eq!(e.state, State::Asking);
        assert_eq!(e.mac.set().asked.len(), 2);
        e.mac.set().allowed[at] = Allowed::Yes;
        e.wait(0.2);
        assert!(e.is_listening());
        assert_eq!(e.mac.set().opened, 1);
    }
}
#[test]
fn a_press_taken_back_before_the_question_asks_nothing() {
    let mut e = Evening::new();
    e.mac.set().allowed = [Allowed::NotAsked; 2];
    e.start().wait(0.5).stop();
    e.ends(State::Off);
    e.start().wait(0.5);
    e.session.cancel();
    e.wait(5.0);
    assert!(e.mac.set().asked.is_empty());
}
#[test]
fn a_program_without_the_sentences_never_asks() {
    let mut e = Evening::new();
    e.mac.set().allowed = [Allowed::Never; 2];
    e.start().wait(5.0);
    e.ends(cannot(Why::Broken));
    assert!(e.mac.set().asked.is_empty() && e.mac.set().opened == 0);
}
#[test]
fn macos_cannot() {
    let mut e = Evening::new();
    e.mac.set().opens = Err(Why::NotOnThisMac);
    e.start().wait(1.0);
    e.ends(cannot(Why::NotOnThisMac));
    e.mac.set().opens = Ok(());
    e.start()
        .wait(0.5)
        .hears(Hearing::Failed(Why::NotOnThisMac))
        .wait(0.1);
    e.ends(cannot(Why::NotOnThisMac));
    // A failure after something was understood keeps it.
    e.start()
        .wait(0.5)
        .hears(part(&["Ali"]))
        .hears(Hearing::Failed(Why::Broken))
        .wait(0.1);
    e.ends(State::Heard(all(&["Ali"])));
    // Somebody spoke, and there is no answer.
    e.start()
        .wait(0.3)
        .loud(VOICE)
        .wait(0.4)
        .loud(ROOM)
        .wait(10.0);
    e.ends(cannot(Why::Broken));
}
