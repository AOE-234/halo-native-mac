//! What happens from the press to the name, without a clock, a thread or an Apple type: time comes in, a state comes out.
use crate::{State, Why, ears::Ears, names};

/// How long the sentence on the screen stands before macOS puts its question.
const NOTICE: f64 = 1.0;
/// For a person to go to the Mac and click.
const ANSWER: f64 = 60.0;
/// For the first sound after the microphone was opened.
const FIRST_SOUND: f64 = 3.0;
/// Without any sound at all for so long, the microphone has gone.
const GONE: f64 = 1.0;
/// Exact zeros for so long: it is switched off.
const DEAD: f64 = 1.5;
/// Silence after the last word.
const SILENCE: f64 = 0.8;
/// The room may be loud, with music on the television. Then this is the end: the words have not changed for so long.
const SAME_WORDS: f64 = 1.2;
const LONGEST: f64 = 6.0;
/// For the last word on it; the first time macOS loads its model. Shorter if something was understood already.
const THINK: (f64, f64) = (8.0, 1.5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Question {
    Microphone,
    Speech,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Allowed {
    Yes,
    No,
    /// macOS has not been asked.
    NotAsked,
    /// Its question is on the screen.
    Waiting,
    /// The app has no sentence for it in Info.plist. Asking would end the program.
    Never,
}
/// What the Mac has understood.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Hearing {
    /// So far.
    Part(Vec<String>),
    /// The last word on it.
    Last(Vec<String>),
    NoSpeech,
    Failed(Why),
}

/// The few things that only the Mac can do. Everything may take a while: it is called on a thread of its own.
pub(crate) trait Mac {
    fn has_microphone(&mut self) -> bool;
    fn allowed(&mut self, question: Question) -> Allowed;
    /// Puts the question and comes back at once; `allowed` has the answer later.
    fn ask(&mut self, question: Question);
    /// Opens the microphone and begins to understand.
    fn open(&mut self, hints: &[String]) -> Result<(), Why>;
    /// The sound since the last time, which is given on to be understood as well. Returns samples in a second.
    fn sound(&mut self, into: &mut Vec<f32>) -> f64;
    fn heard(&mut self) -> Option<Hearing>;
    /// Closes the microphone. What was said is still to be understood.
    fn end(&mut self);
    /// Closes everything and forgets it. Any number of times.
    fn close(&mut self);
}
#[derive(Clone, Copy)]
enum Step {
    Off,
    /// The sentence is on the screen, the question is not yet.
    Notice {
        until: f64,
    },
    Asked {
        question: Question,
        until: f64,
    },
    /// Everything is allowed. The next turn opens the microphone, after `Opening` could be seen.
    Allowed,
    /// Open, but no sound has come.
    Open {
        since: f64,
    },
    Listening {
        since: f64,
        sound: f64,
        voice: f64,
        words: f64,
    },
    Thinking {
        since: f64,
    },
}

pub(crate) struct Session {
    mac: Box<dyn Mac>,
    step: Step,
    ears: Ears,
    hints: Vec<String>,
    words: Vec<String>,
    sound: Vec<f32>,
}
impl Session {
    pub fn new(mac: Box<dyn Mac>) -> Self {
        Self {
            mac,
            step: Step::Off,
            ears: Ears::default(),
            hints: Vec::new(),
            words: Vec::new(),
            sound: Vec::new(),
        }
    }
    pub fn start(&mut self, now: f64, hints: Vec<String>) -> State {
        self.cancel();
        self.hints = hints;
        if !self.mac.has_microphone() {
            return State::Cannot(Why::NoMicrophone);
        }
        self.permissions(now, false)
    }
    pub fn stop(&mut self, now: f64) -> State {
        match self.step {
            Step::Listening { .. } => self.think(now),
            Step::Thinking { .. } => State::Thinking,
            _ => self.finish(State::Off),
        }
    }
    pub fn cancel(&mut self) {
        self.finish(State::Off);
    }
    pub fn is_off(&self) -> bool {
        matches!(self.step, Step::Off)
    }

    fn finish(&mut self, state: State) -> State {
        self.mac.close();
        self.step = Step::Off;
        self.ears = Ears::default();
        self.words.clear();
        self.sound.fill(0.0);
        self.sound.clear();
        state
    }
    /// `noticed`: the sentence has been on the screen for a while.
    fn permissions(&mut self, now: f64, noticed: bool) -> State {
        for question in [Question::Microphone, Question::Speech] {
            match self.mac.allowed(question) {
                Allowed::Yes => continue,
                Allowed::No => return self.finish(refused(question)),
                Allowed::Never => return self.finish(State::Cannot(Why::Broken)),
                Allowed::NotAsked if !noticed => {
                    self.step = Step::Notice {
                        until: now + NOTICE,
                    };
                }
                Allowed::NotAsked => {
                    self.mac.ask(question);
                    self.step = Step::Asked {
                        question,
                        until: now + ANSWER,
                    };
                }
                // From an earlier press.
                Allowed::Waiting => {
                    self.step = Step::Asked {
                        question,
                        until: now + ANSWER,
                    }
                }
            }
            return State::Asking;
        }
        self.step = Step::Allowed;
        State::Opening
    }

    /// Many times a second.
    pub fn turn(&mut self, now: f64) -> State {
        match self.step {
            Step::Off => State::Off,
            Step::Notice { until, .. } if now < until => State::Asking,
            Step::Notice { .. } => self.permissions(now, true),
            Step::Asked { question, until } => match self.mac.allowed(question) {
                Allowed::Waiting if now < until => State::Asking,
                Allowed::Waiting => self.finish(refused(question)),
                _ => self.permissions(now, true),
            },
            Step::Allowed => match self.mac.open(&self.hints) {
                // Opening may have taken a while, and `now` is from before: the first turn after it sets the time.
                Ok(()) => {
                    self.step = Step::Open {
                        since: f64::INFINITY,
                    };
                    State::Opening
                }
                Err(why) => self.finish(State::Cannot(why)),
            },
            Step::Open { since } => self.wait_for_sound(now, since.min(now)),
            Step::Listening {
                since,
                sound,
                voice,
                words,
            } => self.listen(now, since, sound, voice, words),
            Step::Thinking { since } => self.wait_for_words(now, since),
        }
    }
    /// The new sound. Whether there is any, and whether there is a voice in it.
    fn hear(&mut self) -> (bool, bool) {
        self.sound.clear();
        let rate = self.mac.sound(&mut self.sound);
        let voice = self.ears.hear(&self.sound, rate);
        (!self.sound.is_empty(), voice)
    }
    fn wait_for_sound(&mut self, now: f64, since: f64) -> State {
        if self.hear().0 {
            self.step = Step::Listening {
                since: now,
                sound: now,
                voice: now,
                words: now,
            };
            return State::Listening {
                level: self.ears.level,
            };
        }
        if let Some(Hearing::Failed(why)) = self.mac.heard() {
            return self.finish(State::Cannot(why));
        }
        if now - since >= FIRST_SOUND {
            return self.finish(State::Cannot(Why::NoMicrophone));
        }
        self.step = Step::Open { since };
        State::Opening
    }
    fn listen(&mut self, now: f64, since: f64, sound: f64, voice: f64, words: f64) -> State {
        let (new, is_voice) = self.hear();
        let sound = if new { now } else { sound };
        let mut voice = if is_voice { now } else { voice };
        let mut changed = words;
        while let Some(hearing) = self.mac.heard() {
            match hearing {
                Hearing::Part(p) => {
                    if !p.is_empty() && p != self.words {
                        self.words = p;
                        // New words are a voice too, also when the room is so loud that it cannot be told apart.
                        (changed, voice) = (now, now);
                    }
                }
                end => return self.settle(end),
            }
        }
        let understood = !self.words.is_empty();
        let spoke = self.ears.spoke() || understood;
        if !self.ears.alive && now - since >= DEAD || !spoke && now - sound >= GONE {
            return self.finish(State::Cannot(Why::NoMicrophone));
        }
        if now - sound >= GONE
            || spoke && now - voice >= SILENCE
            || understood && now - changed >= SAME_WORDS
            || now - since >= LONGEST
        {
            return self.think(now);
        }
        self.step = Step::Listening {
            since,
            sound,
            voice,
            words: changed,
        };
        State::Listening {
            level: self.ears.level,
        }
    }
    fn think(&mut self, now: f64) -> State {
        self.mac.end();
        self.step = Step::Thinking { since: now };
        State::Thinking
    }
    fn wait_for_words(&mut self, now: f64, since: f64) -> State {
        while let Some(hearing) = self.mac.heard() {
            match hearing {
                Hearing::Part(p) if p.is_empty() => {}
                Hearing::Part(p) => self.words = p,
                end => return self.settle(end),
            }
        }
        let waited = now - since;
        if !self.words.is_empty() && waited >= THINK.1 {
            self.settle(Hearing::NoSpeech)
        } else if waited >= THINK.0 {
            let why = if self.ears.spoke() {
                Hearing::Failed(Why::Broken)
            } else {
                Hearing::NoSpeech
            };
            self.settle(why)
        } else {
            State::Thinking
        }
    }
    /// What was understood on the way counts if the end of it brings nothing.
    fn settle(&mut self, end: Hearing) -> State {
        let (last, otherwise) = match end {
            Hearing::Last(l) | Hearing::Part(l) => (l, State::Nothing),
            Hearing::NoSpeech => (Vec::new(), State::Nothing),
            Hearing::Failed(why) => (Vec::new(), State::Cannot(why)),
        };
        let mut all = names::choices(&last, &self.hints);
        if all.is_empty() {
            all = names::choices(&self.words, &self.hints);
        }
        self.finish(if all.is_empty() {
            otherwise
        } else {
            State::Heard(all)
        })
    }
}
fn refused(question: Question) -> State {
    State::Cannot(match question {
        Question::Microphone => Why::Microphone,
        Question::Speech => Why::Speech,
    })
}
