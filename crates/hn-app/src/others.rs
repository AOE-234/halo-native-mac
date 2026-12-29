//! Which app is in front when it is not Halo, and what that means for a controller. Its buttons may be meant for another
//! game, and then Halo neither hears them nor comes to the front. Many games do not say that they are games, so only what
//! is known not to be one counts: macOS's own apps, and those that name another purpose.
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSString, ns_string};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Who {
    #[default]
    Us,
    /// macOS asks the player something, over Halo.
    Question,
    /// The Mac's own settings, where some controllers are connected.
    Settings,
    /// Known not to be a game.
    App,
    /// A game, or nobody knows.
    PerhapsGame,
}
impl Who {
    /// Halo may come over this by itself.
    pub fn may_be_covered(self) -> bool {
        self != Self::PerhapsGame
    }
    /// A press on a controller may bring the match back from behind this. Once macOS's question is answered, nothing may
    /// be in front that says so, therefore the question counts too.
    pub fn may_be_left(self) -> bool {
        matches!(self, Self::Question | Self::Settings | Self::App)
    }
}

/// `bundle` and `category` as the app's Info.plist has them.
fn who(bundle: Option<&str>, category: Option<&str>) -> Who {
    match (bundle, category) {
        (Some("com.apple.UserNotificationCenter"), _) => Who::Question,
        (Some("com.apple.systempreferences"), _) => Who::Settings,
        // The Mac is locked or wants a password, and nobody can see Halo.
        (Some("com.apple.loginwindow" | "com.apple.SecurityAgent"), _) => Who::PerhapsGame,
        // Touch ID or the password, and the password of a server.
        (Some("com.apple.LocalAuthentication.UIAgent" | "com.apple.NetAuthAgent"), _) => {
            Who::PerhapsGame
        }
        (Some("com.apple.ScreenSaver.Engine"), _) => Who::PerhapsGame,
        // Apple has made games too, and they say so.
        (_, Some(c)) if c.contains("games") => Who::PerhapsGame,
        (Some(b), _) if b.starts_with("com.apple.") => Who::App,
        (Some(_), Some(c)) if !c.is_empty() => Who::App,
        _ => Who::PerhapsGame,
    }
}
fn ask(app: &NSRunningApplication) -> Who {
    // Java, for one, runs without a bundle.
    let Some(place) = app.bundleURL() else {
        return Who::PerhapsGame;
    };
    let category = NSBundle::bundleWithURL(&place).and_then(|b| {
        let value = b.objectForInfoDictionaryKey(ns_string!("LSApplicationCategoryType"))?;
        Some(value.downcast_ref::<NSString>()?.to_string())
    });
    let bundle = app.bundleIdentifier().map(|b| b.to_string());
    who(bundle.as_deref(), category.as_deref())
}

#[derive(Default)]
pub struct Others {
    /// The answer for the app with this number. Its file is read once.
    last: Option<(i32, Who)>,
    /// What was in front before macOS asked something.
    under: Who,
    /// At the last look macOS named no app at all, as it does for an instant when one ends.
    nobody: bool,
}
impl Others {
    /// Main thread. Call it at every turn, or it does not know what a question of macOS lies over. `ours`: another
    /// program that is Halo too, the match. `left`: a match that nobody plays any more. If macOS leaves it in front of the
    /// lobby, that comes back as from behind any app.
    pub fn look(&mut self, in_front: bool, ours: Option<u32>, left: Option<u32>) -> Who {
        self.nobody = false;
        let who = match in_front {
            true => Who::Us,
            false => self.front(ours, left),
        };
        self.over(who)
    }
    /// A question belongs to whatever it lies over: the buttons may still be meant for that.
    fn over(&mut self, who: Who) -> Who {
        match who {
            Who::Question if self.under != Who::Us => self.under,
            Who::Question => who,
            _ => {
                self.under = who;
                who
            }
        }
    }
    fn front(&mut self, ours: Option<u32>, left: Option<u32>) -> Who {
        let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
            self.nobody = true;
            return Who::PerhapsGame;
        };
        let number = app.processIdentifier();
        // macOS may name Halo a moment before Halo itself has heard of it.
        let id = u32::try_from(number).ok();
        if [Some(std::process::id()), ours].contains(&id) {
            return Who::Us;
        }
        if left.is_some() && left == id {
            return Who::App;
        }
        match self.last {
            Some((known, who)) if known == number => who,
            _ => {
                let who = ask(&app);
                self.last = Some((number, who));
                who
            }
        }
    }
}

/// Whether somebody plays another game while a match of Halo runs. Then the lobby stays behind that when the match ends.
/// When a match ends, macOS puts any app in front, or none, before the lobby hears of it, and that is nobody's game. So
/// it counts only if it was there for a while and the match was too. In doubt the lobby comes to the front.
#[derive(Debug, Default)]
pub struct OtherGame {
    since: Option<f64>,
    seconds: f64,
}
impl OtherGame {
    const LONG: f64 = 1.;

    /// For every turn of a match. `runs`: macOS still has its app.
    pub fn look(&mut self, who: Who, others: &Others, runs: bool, now: f64) {
        if others.nobody || !runs {
            return;
        }
        if who.may_be_covered() {
            *self = Self::default();
        } else {
            self.seconds = now - *self.since.get_or_insert(now);
        }
    }
    pub fn is_there(&self) -> bool {
        self.seconds >= Self::LONG
    }
}
/// Whether macOS still has this program as an app.
pub fn runs(id: u32) -> bool {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(id as i32);
    app.is_some_and(|app| !app.isTerminated())
}

/// macOS gives the screen back after its question, as a rule.
const GIVES_BACK: f64 = 0.7;

/// Brings Halo back after macOS's question about Bluetooth, if macOS does not: nobody can click then who has only a
/// controller. Once for a question, and only if it was Halo that it came in front of.
#[derive(Debug, Default)]
pub struct AfterQuestion {
    from_us: bool,
    /// The question was in front while macOS waited for the answer.
    asked: bool,
    answered: Option<f64>,
}
impl AfterQuestion {
    /// True once, when Halo has to come to the front.
    pub fn look(&mut self, who: Who, asking: bool, now: f64) -> bool {
        match who {
            Who::Us => {
                *self = Self {
                    from_us: true,
                    ..Self::default()
                };
                return false;
            }
            Who::Question if asking => {
                // It takes as long as it takes.
                (self.asked, self.answered) = (true, None);
                return false;
            }
            Who::PerhapsGame => *self = Self::default(),
            _ => {}
        }
        if !(self.from_us && self.asked) {
            // Somebody went to another app by themselves.
            self.from_us &= who == Who::Question;
            return false;
        }
        if asking || now - *self.answered.get_or_insert(now) < GIVES_BACK {
            return false;
        }
        *self = Self::default();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What these say in their own Info.plist, from Smash Couch's check of 27 December 2026.
    #[test]
    fn only_what_is_known_to_be_no_game_may_be_covered() {
        let games = Some("public.app-category.games");
        for (bundle, category, expected) in [
            (Some("com.apple.finder"), None, Who::App),
            (Some("com.apple.systempreferences"), None, Who::Settings),
            // The lock screen, a window for the password, the screen saver.
            (Some("com.apple.loginwindow"), None, Who::PerhapsGame),
            (Some("com.apple.SecurityAgent"), None, Who::PerhapsGame),
            (Some("com.apple.ScreenSaver.Engine"), None, Who::PerhapsGame),
            (
                Some("com.apple.LocalAuthentication.UIAgent"),
                None,
                Who::PerhapsGame,
            ),
            (Some("com.apple.NetAuthAgent"), None, Who::PerhapsGame),
            (
                Some("org.mozilla.firefox"),
                Some("public.app-category.productivity"),
                Who::App,
            ),
            (Some("com.apple.Chess"), games, Who::PerhapsGame),
            (Some("org.ryujinx.Ryujinx"), games, Who::PerhapsGame),
            (
                Some("org.aoe234.smashcouch.runtime59"),
                None,
                Who::PerhapsGame,
            ),
            (Some("com.mojang.minecraftlauncher"), None, Who::PerhapsGame),
            (Some("com.roblox.RobloxPlayer"), None, Who::PerhapsGame),
            (Some("com.valvesoftware.steam"), Some(""), Who::PerhapsGame),
            (None, None, Who::PerhapsGame),
            (
                None,
                Some("public.app-category.utilities"),
                Who::PerhapsGame,
            ),
            (
                Some("com.apple.UserNotificationCenter"),
                None,
                Who::Question,
            ),
        ] {
            assert_eq!(who(bundle, category), expected, "{bundle:?} {category:?}");
        }
    }

    /// Smash is being played, Halo's lobby is open behind it, and macOS asks something.
    #[test]
    fn a_question_belongs_to_what_it_lies_over() {
        use Who::*;
        for (before, expected) in [
            (PerhapsGame, PerhapsGame),
            (Settings, Settings),
            (App, App),
            (Us, Question),
        ] {
            let mut others = Others::default();
            others.over(before);
            for _ in 0..100 {
                assert_eq!(others.over(Question), expected, "{before:?}");
            }
        }
        // Halo was in front once, then the game came, then the question.
        let mut others = Others::default();
        let seen = [Us, Question, Us, PerhapsGame, Question].map(|w| others.over(w));
        assert_eq!(seen, [Us, Question, Us, PerhapsGame, PerhapsGame]);
    }
    #[test]
    fn a_match_comes_back_from_behind_a_question_but_never_over_a_game() {
        use Who::*;
        let called = |before| {
            let mut others = Others::default();
            others.over(before);
            others.over(Question).may_be_left()
        };
        assert!(called(Us) && called(App) && !called(PerhapsGame));
        assert!(!PerhapsGame.may_be_left() && !Us.may_be_left());
        // Nor does a match that had to wait for the last one start over it.
        assert!(!PerhapsGame.may_be_covered() && Us.may_be_covered() && App.may_be_covered());
    }

    /// What was in front for how long, and whether the match still ran, up to its end.
    #[test]
    fn only_another_game_that_was_there_during_the_match_keeps_the_lobby_behind() {
        let game = Some(Who::PerhapsGame);
        let stays = |looks: &[(Option<Who>, f64, bool)]| {
            let (mut other, mut now) = (OtherGame::default(), 0.);
            for (who, seconds, runs) in looks {
                let others = Others {
                    nobody: who.is_none(),
                    ..Others::default()
                };
                let end = now + seconds;
                while now < end {
                    now += 0.03;
                    other.look(who.unwrap_or(Who::PerhapsGame), &others, *runs, now);
                }
            }
            other.is_there()
        };
        let mission = (Some(Who::Us), 600., true);
        // Every evening: the match ends, and Chrome or nobody is in front before the lobby looks.
        assert!(!stays(&[mission]));
        assert!(!stays(&[mission, (game, 0.3, true)]));
        assert!(!stays(&[mission, (None, 0.3, true), (game, 0.3, true)]));
        // It takes its time to go.
        assert!(!stays(&[mission, (None, 5., true)]));
        assert!(!stays(&[mission, (game, 0.3, true), (game, 5., false)]));
        // Somebody plays Smash while the match is paused, and it ends there.
        assert!(stays(&[mission, (game, 1.5, true)]));
        assert!(stays(&[mission, (game, 60., true), (None, 0.3, true)]));
        // They were back in Halo before the end.
        assert!(!stays(&[(game, 60., true), mission, (game, 0.3, true)]));
        assert!(!stays(&[(game, 60., true), (Some(Who::App), 0.1, true)]));
    }

    /// This test itself has no bundle, as Java has none.
    #[test]
    fn a_program_without_a_bundle_is_no_error() {
        let this = NSRunningApplication::currentApplication();
        assert_eq!(ask(&this), Who::PerhapsGame);
    }

    /// Seconds until Halo comes back by itself, with this in front after the question.
    fn back(before: Who, asked_for: f64, after: Who) -> Option<f64> {
        let mut q = AfterQuestion::default();
        q.look(Who::Us, false, 0.);
        q.look(before, false, 0.1);
        let mut now = 0.1;
        while now < asked_for {
            now += 0.1;
            assert!(!q.look(Who::Question, true, now), "not over the question");
        }
        let answered = now;
        let mut found = None;
        while now < answered + 60. {
            now += 0.1;
            if q.look(after, false, now) {
                assert!(found.is_none(), "only once");
                found = Some(now - answered);
            }
        }
        found
    }
    #[test]
    fn halo_comes_back_after_the_question_however_long_it_took() {
        for minutes in [0.1, 1., 20.] {
            for after in [Who::App, Who::Question] {
                let time = back(Who::Us, minutes * 60., after).unwrap();
                assert!(time < 2., "{minutes} {after:?}");
            }
        }
        // macOS has done it.
        assert_eq!(back(Who::Us, 25., Who::Us), None);
        // Never over a game, and never when it was not Halo that the question came in front of.
        assert_eq!(back(Who::Us, 25., Who::PerhapsGame), None);
        assert_eq!(back(Who::App, 25., Who::App), None);
        assert_eq!(back(Who::PerhapsGame, 25., Who::App), None);
    }
}
