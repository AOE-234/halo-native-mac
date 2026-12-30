//! What the menu does by itself while nobody has a controller in their hands: it cannot wait for a press then. Only
//! decisions, so that a test goes through an evening in no time.
use crate::ScreenPage;
use hn_input::pairing::Bluetooth;

/// The page about macOS's questions can be read this long before the question itself comes up in front of it.
const READ: f64 = 3.;
/// And this long before the menu goes on without a press.
const GO_ON: f64 = 8.;
/// Controllers that were on a moment ago need this long to come back, after a match as after the start.
const COME_BACK: f64 = 4.;

/// What the menu shows now, and who is there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scene {
    pub now: f64,
    pub page: ScreenPage,
    pub in_game: bool,
    /// Halo is in front. Behind another app nothing opens, nothing is asked, and nothing listens because of it.
    pub in_front: bool,
    pub bluetooth: Bluetooth,
    /// Any controller is connected, whether or not somebody plays with it.
    pub connected: bool,
    /// Somebody has a place and a controller to play with, so not only half a pair of Joy-Cons.
    pub playing: bool,
    /// The connecting page greets a controller that has just come.
    pub greeting: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The page about macOS's questions.
    Setup,
    /// Have macOS ask about Bluetooth now.
    Ask,
    /// From that page to the lobby.
    GoOn,
    /// The page for connecting a controller, which looks for one.
    Connect,
    /// Back to the lobby: somebody has come.
    Lobby,
}

#[derive(Clone, Debug)]
pub(crate) struct Nobody {
    /// This start may ask the player something: not a run that ends by itself, for a check.
    pub may_ask: bool,
    page: Option<(ScreenPage, f64)>,
    asked: bool,
    since: Option<f64>,
    /// The connecting page was opened from here.
    opened: bool,
    /// And somebody closed it, by mouse or keyboard. It stays closed until there has been a controller.
    closed: bool,
}
impl Default for Nobody {
    fn default() -> Self {
        Self {
            may_ask: true,
            page: None,
            asked: false,
            since: None,
            opened: false,
            closed: false,
        }
    }
}

impl Nobody {
    pub(crate) fn automatic(&self) -> bool {
        self.opened
    }
    /// Call it some times a second, and do what it says.
    pub fn look(&mut self, scene: &Scene) -> Option<Step> {
        let now = scene.now;
        // The page for connecting listens, and that alone has macOS ask.
        if scene.in_game || !self.may_ask {
            (self.since, self.page, self.opened) = (None, None, false);
            return None;
        }
        if scene.connected {
            (self.since, self.closed) = (None, false);
        }
        let since = match self.page {
            Some((page, since)) if page == scene.page => since,
            _ => now,
        };
        self.page = Some((scene.page, since));
        if !scene.in_front {
            self.since = None;
            return None;
        }
        let shown = now - since;
        let unasked = scene.bluetooth == Bluetooth::Unknown;
        match scene.page {
            ScreenPage::Setup => {
                if unasked && !self.asked && shown >= READ {
                    self.asked = true;
                    return Some(Step::Ask);
                }
                // While macOS asks, somebody has to go to the Mac anyway.
                let open = matches!(scene.bluetooth, Bluetooth::Unknown | Bluetooth::Asking);
                (!open && !scene.connected && shown >= GO_ON).then_some(Step::GoOn)
            }
            // macOS forgets the yes when there is a new version of the app. So the question comes at every start that needs it,
            // before anybody plays.
            ScreenPage::Lobby if unasked && !self.asked && !scene.playing => Some(Step::Setup),
            ScreenPage::Lobby => {
                self.closed |= std::mem::take(&mut self.opened) && !scene.connected;
                if scene.connected || self.closed {
                    return None;
                }
                let since = *self.since.get_or_insert(now);
                (now - since >= COME_BACK).then(|| {
                    (self.opened, self.since) = (true, None);
                    Step::Connect
                })
            }
            ScreenPage::Connect if self.opened && scene.playing && !scene.greeting => {
                self.opened = false;
                Some(Step::Lobby)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Evening {
        nobody: Nobody,
        scene: Scene,
    }
    impl Evening {
        fn new(page: ScreenPage, bluetooth: Bluetooth) -> Self {
            Self {
                nobody: Nobody::default(),
                scene: Scene {
                    now: 0.,
                    page,
                    in_game: false,
                    in_front: true,
                    bluetooth,
                    connected: false,
                    playing: false,
                    greeting: false,
                },
            }
        }
        /// The first thing that happens in so many seconds, and after how many.
        fn wait(&mut self, seconds: f64) -> Option<(Step, f64)> {
            let began = self.scene.now;
            while self.scene.now < began + seconds {
                self.scene.now += 0.25;
                if let Some(step) = self.nobody.look(&self.scene) {
                    return Some((step, self.scene.now - began));
                }
            }
            None
        }
    }

    #[test]
    fn the_first_start_needs_one_click_and_no_other_press() {
        let mut e = Evening::new(ScreenPage::Setup, Bluetooth::Unknown);
        let (step, after) = e.wait(60.).unwrap();
        assert!(step == Step::Ask && after >= READ);
        // It waits for the click as long as that takes, and asks once.
        e.scene.bluetooth = Bluetooth::Asking;
        assert_eq!(e.wait(600.), None);
        for answer in [Bluetooth::On, Bluetooth::Denied, Bluetooth::Off] {
            let mut e = Evening {
                nobody: e.nobody.clone(),
                ..Evening::new(ScreenPage::Setup, answer)
            };
            e.scene.now = 700.;
            assert_eq!(e.wait(60.).unwrap().0, Step::GoOn, "{answer:?}");
        }
        // Whoever has a controller reads as long as they like.
        e.scene.bluetooth = Bluetooth::On;
        e.scene.connected = true;
        assert_eq!(e.wait(600.), None);
    }

    /// The player has read that page long ago, and a new version makes macOS forget his yes.
    #[test]
    fn the_question_comes_at_the_start_and_not_in_the_middle_of_an_evening() {
        let mut e = Evening::new(ScreenPage::Lobby, Bluetooth::Unknown);
        assert_eq!(e.wait(1.).unwrap().0, Step::Setup);
        e.scene.page = ScreenPage::Setup;
        assert_eq!(e.wait(60.).unwrap().0, Step::Ask);
        // Whatever becomes of it, this start asks no second time.
        e.scene.page = ScreenPage::Lobby;
        e.scene.connected = true;
        assert_eq!(e.wait(600.), None);
        // Not over the heads of those who are playing already, and not in a run for a check.
        let mut e = Evening::new(ScreenPage::Lobby, Bluetooth::Unknown);
        (e.scene.connected, e.scene.playing) = (true, true);
        assert_eq!(e.wait(600.), None);
        for page in [ScreenPage::Lobby, ScreenPage::Setup] {
            let mut e = Evening::new(page, Bluetooth::Unknown);
            e.nobody.may_ask = false;
            assert_eq!(e.wait(600.), None);
        }
    }

    #[test]
    fn without_a_controller_the_page_opens_and_closes_by_itself() {
        let mut e = Evening::new(ScreenPage::Lobby, Bluetooth::On);
        let (step, after) = e.wait(60.).unwrap();
        assert!(step == Step::Connect && after >= COME_BACK);
        e.scene.page = ScreenPage::Connect;
        assert_eq!(e.wait(600.), None);
        // It comes, is pressed and greeted. Then the lobby.
        (e.scene.connected, e.scene.greeting) = (true, true);
        assert_eq!(e.wait(60.), None);
        e.scene.playing = true;
        assert_eq!(e.wait(60.), None);
        e.scene.greeting = false;
        assert_eq!(e.wait(1.).unwrap().0, Step::Lobby);
        e.scene.page = ScreenPage::Lobby;
        assert_eq!(e.wait(600.), None);
        // Its battery is empty, and there is no other one.
        (e.scene.connected, e.scene.playing) = (false, false);
        assert_eq!(e.wait(60.).unwrap().0, Step::Connect);
    }

    #[test]
    fn behind_another_app_nothing_opens_by_itself() {
        for bluetooth in [Bluetooth::On, Bluetooth::Unknown] {
            let mut e = Evening::new(ScreenPage::Lobby, bluetooth);
            e.scene.in_front = false;
            assert_eq!(e.wait(600.), None);
            // Back in front it begins from the beginning: a controller gets its time to come.
            e.scene.in_front = true;
            let (step, after) = e.wait(60.).unwrap();
            let on = bluetooth == Bluetooth::On;
            assert_eq!(step, if on { Step::Connect } else { Step::Setup });
            assert!(!on || after >= COME_BACK);
        }
    }

    #[test]
    fn whoever_closes_the_page_by_hand_is_left_in_peace() {
        let mut e = Evening::new(ScreenPage::Lobby, Bluetooth::On);
        assert_eq!(e.wait(60.).unwrap().0, Step::Connect);
        e.scene.page = ScreenPage::Connect;
        e.wait(5.);
        e.scene.page = ScreenPage::Lobby;
        assert_eq!(e.wait(600.), None);
        // Until a controller has been there again.
        e.scene.connected = true;
        assert_eq!(e.wait(5.), None);
        e.scene.connected = false;
        assert_eq!(e.wait(60.).unwrap().0, Step::Connect);
        // One that was opened for a friend stays for the next friend.
        let mut e = Evening::new(ScreenPage::Connect, Bluetooth::On);
        (e.scene.connected, e.scene.playing) = (true, true);
        assert_eq!(e.wait(600.), None);
        // And nothing of this happens during a match.
        let mut e = Evening::new(ScreenPage::Lobby, Bluetooth::On);
        e.scene.in_game = true;
        assert_eq!(e.wait(600.), None);
    }
}
