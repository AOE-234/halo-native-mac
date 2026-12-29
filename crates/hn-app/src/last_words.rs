//! The end of a match when the Mac is shut down, restarted or logged out. macOS asks every app, and does not wait long; the
//! lobby then gives its match 1.5 seconds. The engine is asked to end as always, and what it has saved until then is put
//! on the disk.
use hn_abi::{MccHost, services::MatchState};
use hn_input::{Input, PLAYERS};
use hn_mcc::Mcc;
use hn_menu::Checkpoints;
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

/// The engine has this long. After that there has to be time to write its last checkpoint, before the lobby ends us.
const LIMIT: Duration = Duration::from_millis(900);

/// So long after its motors were switched off a controller is surely still: a pulse of rumble lasts half a second, and the
/// controllers are told on threads that end with us.
const STILL: Duration = Duration::from_millis(600);

static TOLD: AtomicBool = AtomicBool::new(false);
extern "C" fn told(_: libc::c_int) {
    TOLD.store(true, SeqCst);
}
/// From now on SIGTERM, by which the lobby ends its match, is only noted: [`is_told`]. Before this it ends the program at
/// once, which costs nothing while nothing has been played.
pub fn listen() {
    // SAFETY: an all-zero `sigaction` is valid, and the handler only sets a flag.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = told as *const () as usize;
        action.sa_flags = libc::SA_RESTART | libc::SA_ONSTACK;
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
    }
}
pub fn is_told() -> bool {
    TOLD.load(SeqCst)
}

/// No motor runs from now on, whatever the engine still asks for: nobody could stop it when we are gone. Gives how long
/// that takes.
fn quiet(input: &Input) -> Duration {
    let runs = |player| input.running_motors(player) != Default::default();
    let any = (0..PLAYERS).any(runs);
    input.mute(true);
    if any { STILL } else { Duration::ZERO }
}

/// Asks the engine to end and waits for that, but no longer than `limit`. `keep` puts what it has saved on the disk, at
/// every look and once more at the end. The motors are off first, and have the time to stop.
fn end_within(
    limit: Duration,
    input: &Input,
    ask: impl FnOnce(),
    mut is_over: impl FnMut() -> bool,
    mut keep: impl FnMut(),
) {
    let asked = Instant::now();
    let still = quiet(input);
    ask();
    while (!is_over() || asked.elapsed() < still) && asked.elapsed() < limit {
        keep();
        std::thread::sleep(Duration::from_millis(5));
    }
    keep();
}

/// What a match keeps of its mission. Its loop has it, and whoever has to end it at once.
pub struct Saves {
    mcc: &'static Mcc,
    input: Arc<Input>,
    /// A film has checkpoints too, and they are nobody's.
    is_film: bool,
    checkpoints: RefCell<Checkpoints>,
    /// How long it has been played, without the time in the menu.
    pub played: Cell<Duration>,
    /// The newest checkpoint could not be written.
    pub unsaved: Cell<bool>,
}
impl Saves {
    pub fn new(
        mcc: &'static Mcc,
        input: Arc<Input>,
        is_film: bool,
        checkpoints: Checkpoints,
    ) -> Self {
        Self {
            mcc,
            input,
            is_film,
            checkpoints: RefCell::new(checkpoints),
            played: Cell::default(),
            unsaved: Cell::default(),
        }
    }
    /// One that cannot be written, such as on a full disk, does not end the match: the one before is still there, and the
    /// next checkpoint tries again.
    pub fn keep(&self) {
        let saved = self.mcc.take_saved_game();
        let Some(game) = saved.filter(|_| !self.is_film) else {
            return;
        };
        let began = Instant::now();
        let kept = self.checkpoints.borrow_mut().keep(&game, self.played.get());
        self.unsaved.set(kept.is_err());
        match kept {
            Ok(file) => crate::note(&format!(
                "saved game in {}, {} ms",
                file.display(),
                began.elapsed().as_millis()
            )),
            Err(e) => crate::note(&format!("this checkpoint is not saved: {e}")),
        }
    }
    /// The mission is over.
    pub fn finish(&self) -> Result<(), String> {
        self.checkpoints.borrow_mut().finish()
    }
    /// The Mac does not wait: ends the match as far as there is time.
    pub fn end_now(&self) {
        let is_over = || matches!(self.mcc.state(), MatchState::Ended { .. });
        let ask = || self.mcc.request_exit();
        end_within(LIMIT, &self.input, ask, is_over, || self.keep());
    }
}

/// Adds up how long a match has been played, from one look to the next. The first look at which it plays is where it
/// begins: loading, and the time that a match loaded ahead waited in the lobby, are nobody's play.
#[derive(Default)]
pub struct Played {
    last: Option<Instant>,
}
impl Played {
    /// What was played since the last look.
    pub fn look(&mut self, now: Instant, plays: bool) -> Duration {
        let last = std::mem::replace(&mut self.last, plays.then_some(now));
        last.filter(|_| plays)
            .map_or(Duration::ZERO, |last| now - last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::{InputHost, services::PadState};
    use hn_input::{MotorSink, Motors};
    use std::sync::Mutex;

    /// Two played for twenty minutes. Then one alone pressed Play by mistake, after 90 seconds in the lobby in which the
    /// match was loaded already, and left after 20 seconds.
    #[test]
    fn a_wait_in_the_lobby_is_not_played_and_hides_nobodys_checkpoint() {
        use hn_menu::{Places, Progress};
        let root = std::env::temp_dir().join(format!("hn-played-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("game")).unwrap();
        let places = Places::open(&root.join("private"), &root.join("game")).unwrap();
        let keep = |players, played| {
            let note = Progress {
                game: "halo3".into(),
                map: 70,
                mission: -1,
                players,
                ..Progress::default()
            };
            Checkpoints::new(places.clone(), "halo3-70".into(), Some(note), None)
                .keep(&[players as u8; 9], played)
                .unwrap()
        };
        keep(2, Duration::from_secs(1200));
        let (began, mut played) = (Instant::now(), Played::default());
        let mut all = played.look(began, false);
        for ms in (90_000..=110_000).step_by(8) {
            all += played.look(began + Duration::from_millis(ms), true);
        }
        assert_eq!(all, Duration::from_secs(20));
        let note = std::fs::read_to_string(keep(1, all).with_extension("json")).unwrap();
        assert!(note.contains("\"played\": 20"), "{note}");
        let offered = places.progress();
        assert_eq!((offered.len(), offered[0].players), (1, 2), "{offered:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_the_engine_saves_at_its_end_is_kept() {
        let (asked, kept) = (Cell::new(None::<Instant>), Cell::new(0));
        let since = || asked.get().map_or(Duration::ZERO, |at| at.elapsed());
        // It hands over one more checkpoint in the moment it ends.
        let ends = || since() > Duration::from_millis(60);
        let saves = || {
            if ends() {
                kept.set(kept.get() + 1);
            }
        };
        let began = Instant::now();
        end_within(
            Duration::from_secs(20),
            &Input::new(),
            || asked.set(Some(Instant::now())),
            ends,
            saves,
        );
        assert!(kept.get() >= 1, "the last checkpoint is lost");
        assert!(began.elapsed() < Duration::from_secs(10), "it waits on");
    }

    #[test]
    fn an_engine_that_does_not_end_never_holds_the_mac_up() {
        let (began, kept) = (Instant::now(), Cell::new(0));
        let limit = Duration::from_millis(100);
        let keep = || kept.set(kept.get() + 1);
        end_within(limit, &Input::new(), || {}, || false, keep);
        assert!(began.elapsed() >= limit && kept.get() > 1);
        assert!(began.elapsed() < Duration::from_secs(5));
        // The lobby ends whoever is still there after this.
        assert!(LIMIT + Duration::from_millis(500) < crate::lobby::LAST_WORDS);
    }

    #[test]
    fn no_controller_hums_on_after_a_log_out() {
        #[derive(Clone, Default)]
        struct Motor(Arc<Mutex<Vec<(usize, Motors)>>>);
        impl MotorSink for Motor {
            fn set(&self, player: usize, motors: Motors) {
                self.0.lock().unwrap().push((player, motors));
            }
        }
        let (input, motor) = (Input::new(), Motor::default());
        input.set_motor_sink(Some(Box::new(motor.clone())));
        for player in [0, 2] {
            input.publish(player, Some(PadState::default()));
            input.set_can_rumble(player, true);
        }
        input.rumble(2, 40_000, 100);
        motor.0.lock().unwrap().clear();
        // The engine ends at once, and asks for rumble until then and after.
        let shake = || {
            input.rumble(0, 65_535, 0);
            input.rumble(2, 65_535, 0);
        };
        let began = Instant::now();
        end_within(LIMIT, &input, shake, || true, shake);
        assert_eq!(*motor.0.lock().unwrap(), [(2, Motors::default())]);
        assert!(began.elapsed() > Duration::from_millis(500), "a pulse");
        // Without rumble nobody waits for it.
        let began = Instant::now();
        end_within(LIMIT, &Input::new(), || {}, || true, || {});
        assert!(began.elapsed() < Duration::from_millis(400));
        assert!(STILL < LIMIT);
    }

    /// Not a test: a match that is told to end. `lobby::tests` starts it.
    #[test]
    #[ignore = "a helper for a_match_saves_before_the_mac_logs_out"]
    fn a_match_that_is_told_to_end() {
        listen();
        println!("listening");
        let began = Instant::now();
        while !is_told() && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The engine takes a moment.
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(std::env::var("HN_LEFT").unwrap(), "the last checkpoint").unwrap();
    }
}
