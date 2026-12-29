//! What becomes of a match's window: its way to the front, and when its screen goes. Decisions only: the tests make
//! the screens up.
use objc2_core_graphics::CGDirectDisplayID;
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// What to do about a match's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// It lies on this screen now.
    On(CGDirectDisplayID),
    /// Its screen has gone.
    Lost,
    /// macOS has left it as a small window, or nowhere. It has to fill this screen.
    Fill(CGDirectDisplayID),
}

/// Keeps an eye on the screen of a match. A player's own move is only noticed. Only when the screen itself went is the
/// window made to fill another one, and only if it was full before.
#[derive(Debug)]
pub struct Keeper {
    home: Option<CGDirectDisplayID>,
    full: bool,
    /// The screen has gone: where the window has been since when, and how often it was asked to fill that.
    lost: Option<(Option<CGDirectDisplayID>, f64, u32)>,
}

/// A match opens full, or has to become so: a question of macOS or another app may have been in the way.
impl Default for Keeper {
    fn default() -> Self {
        Self {
            home: None,
            full: true,
            lost: Some((None, 0., 0)),
        }
    }
}

/// macOS needs a moment to move a window, and Hotbar one to turn the Mac's own screen on again.
const SETTLED: f64 = 1.;
/// Then it stays as macOS wants it.
const TRIES: u32 = 3;

impl Keeper {
    /// `there`: the screens somebody can see. `on`: where most of the window is. `full`: it fills that screen.
    /// `front`: no other app and no question of macOS is in front. Behind one macOS may not make a window full.
    pub fn look(
        &mut self,
        there: &[CGDirectDisplayID],
        on: Option<CGDirectDisplayID>,
        full: bool,
        front: bool,
        now: f64,
    ) -> Option<Change> {
        let on = on.filter(|id| there.contains(id));
        let Some((place, since, tries)) = self.lost else {
            if self.home.is_some_and(|home| !there.contains(&home)) {
                self.lost = Some((on, now, 0));
                return Some(Change::Lost);
            }
            self.full = full;
            let moved = on.is_some() && on != self.home;
            self.home = on.or(self.home);
            return on.filter(|_| moved).map(Change::On);
        };
        if on != place {
            self.lost = Some((on, now, tries));
            return None;
        }
        if now - since < SETTLED * f64::from(tries + 1) {
            return None;
        }
        // The stand-in is all there is. Nobody can see anything yet.
        let target = on.or(there.first().copied())?;
        if on.is_some() && (full || !self.full || tries == TRIES) {
            (self.lost, self.home) = (None, on);
            return Some(Change::On(target));
        }
        if !front {
            self.lost = Some((place, now, tries));
            return None;
        }
        self.lost = Some((place, now, (tries + 1).min(TRIES)));
        Some(Change::Fill(target))
    }
}

/// Whether a program with this name is one of macOS's own questions. They need a click, however long that takes.
pub(crate) fn is_question(bundle: &str) -> bool {
    const THEIRS: [&str; 5] = [
        "com.apple.UserNotificationCenter",
        "com.apple.SecurityAgent",
        "com.apple.loginwindow",
        "com.apple.LocalAuthentication.UIAgent",
        "com.apple.NetAuthAgent",
    ];
    THEIRS.contains(&bundle)
}

/// What is in front when a match comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Front {
    /// The lobby, this match, or nothing at all.
    Halo,
    /// macOS asks something. It lies over everything until it is answered.
    Question,
    /// Somebody has left the lobby meanwhile.
    Other,
}
/// The way to the front for a match whose window comes over the lobby's. It never takes the front from another app.
#[derive(Debug, Default)]
pub(crate) struct Rise {
    asked: Option<f64>,
    tries: u32,
    other: Option<f64>,
    over: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rising {
    Wait,
    /// Come to the front.
    Ask,
    /// It is there.
    There,
    /// Another app has the front, or macOS does not give it. The match's own menu brings it back.
    Behind,
}
impl Rise {
    /// macOS may say no while the lobby has not agreed yet.
    const AGAIN: f64 = 0.1;
    const TRIES: u32 = 20;
    /// When a program ends macOS puts any app in front for an instant.
    const STAYS: f64 = 0.3;

    pub fn is_over(&self) -> bool {
        self.over
    }
    /// For every turn. `active`: macOS has given this program the front.
    pub fn look(&mut self, active: bool, front: Front, now: f64) -> Rising {
        if self.over {
            return Rising::Wait;
        }
        if active {
            self.over = true;
            return Rising::There;
        }
        match front {
            Front::Question => {
                (self.asked, self.tries, self.other) = (None, 0, None);
                Rising::Wait
            }
            Front::Other => {
                self.over = now - *self.other.get_or_insert(now) >= Self::STAYS;
                match self.over {
                    true => Rising::Behind,
                    false => Rising::Wait,
                }
            }
            Front::Halo => {
                self.other = None;
                if self.asked.is_some_and(|at| now - at < Self::AGAIN) {
                    return Rising::Wait;
                }
                self.over = self.tries == Self::TRIES;
                if self.over {
                    return Rising::Behind;
                }
                (self.asked, self.tries) = (Some(now), self.tries + 1);
                Rising::Ask
            }
        }
    }
}

/// A match's window covers the whole screen that it is on, also when somebody moves it or puts it over half of
/// one. Where macOS keeps it smaller it is not asked again and again. As the lobby's `Fit`.
#[derive(Debug, Default)]
pub(crate) struct Cover(Option<(NSRect, NSRect)>);
impl Cover {
    pub fn is_due(&mut self, screen: NSRect, window: NSRect) -> bool {
        let now = Some((screen, window));
        std::mem::replace(&mut self.0, now) != now && window != screen
    }
}

/// The part of a window over a whole screen that nothing hides: below the strip beside a MacBook's camera.
pub(crate) fn below_the_camera(window: NSSize, strip: f64) -> NSRect {
    let height = (window.height - strip.max(0.)).max(1.);
    NSRect::new(NSPoint::ZERO, NSSize::new(window.width, height))
}

/// The next screen from left to right, then the first again.
pub(crate) fn next_screen(
    all: &[(CGDirectDisplayID, NSRect)],
    on: Option<CGDirectDisplayID>,
) -> Option<NSRect> {
    let mut all = all.to_vec();
    all.sort_by(|(_, a), (_, b)| {
        let (a, b) = (a.origin, b.origin);
        a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
    });
    let here = all.iter().position(|s| Some(s.0) == on);
    let next = here.map_or(0, |i| (i + 1) % all.len());
    all.get(next).map(|s| s.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [u32; 2] = [4, 1];
    /// A match that has come to the television as it should.
    fn opened() -> Keeper {
        let mut keeper = Keeper::default();
        assert_eq!(keeper.look(&BOTH, Some(4), true, true, -2.), None);
        assert_eq!(
            keeper.look(&BOTH, Some(4), true, true, 0.),
            Some(Change::On(4))
        );
        keeper
    }

    #[test]
    fn a_players_own_move_is_left_alone() {
        let mut keeper = opened();
        assert_eq!(keeper.look(&BOTH, Some(4), true, true, 1.), None);
        // Hotbar takes it out of full screen, moves it and makes it full again. Fn F leaves it small for good.
        assert_eq!(keeper.look(&BOTH, Some(4), false, true, 2.), None);
        assert_eq!(
            keeper.look(&BOTH, Some(1), false, true, 2.5),
            Some(Change::On(1))
        );
        for i in 0..100 {
            assert_eq!(
                keeper.look(&BOTH, Some(1), false, true, 3. + f64::from(i)),
                None
            );
        }
        // In Mission Control a full one is dragged over as it is.
        let mut dragged = opened();
        assert_eq!(
            dragged.look(&BOTH, Some(1), true, true, 1.),
            Some(Change::On(1))
        );
        assert_eq!(dragged.look(&BOTH, Some(1), true, true, 9.), None);
        // Another screen comes, and one goes where the match is not.
        assert_eq!(keeper.look(&[1, 4, 5], Some(1), true, true, 200.), None);
        assert_eq!(keeper.look(&[1], Some(1), true, true, 201.), None);
    }
    /// One look every quarter of a second from `from` on, as long as nothing is to be done.
    fn wait(
        k: &mut Keeper,
        there: &[u32],
        on: Option<u32>,
        full: bool,
        from: f64,
    ) -> (f64, Change) {
        let mut looks = (1..100).map(|i| from + f64::from(i) * 0.25);
        looks
            .find_map(|now| Some((now, k.look(there, on, full, true, now)?)))
            .expect("nothing was done")
    }
    #[test]
    fn a_match_whose_screen_went_fills_the_one_that_is_left() {
        let mut keeper = opened();
        // The cable comes out. For four seconds there is only macOS's stand-in.
        assert_eq!(keeper.look(&[], None, false, true, 1.), Some(Change::Lost));
        for i in 0..16 {
            let now = 1.25 + f64::from(i) * 0.25;
            assert_eq!(keeper.look(&[], None, false, true, now), None);
        }
        // The Mac's own is on again, and macOS puts a small window there.
        assert_eq!(keeper.look(&[1], Some(1), false, true, 5.25), None);
        let (at, what) = wait(&mut keeper, &[1], Some(1), false, 5.25);
        assert_eq!(what, Change::Fill(1));
        assert!((6. ..7.).contains(&at), "{at}");
        let (at, what) = wait(&mut keeper, &[1], Some(1), true, at);
        assert_eq!(what, Change::On(1));
        // The other one comes back, and nobody pulls the match over.
        assert_eq!(keeper.look(&BOTH, Some(1), true, true, at + 1.), None);
    }
    #[test]
    fn a_window_that_macos_moved_by_itself_is_not_touched() {
        let mut keeper = opened();
        assert_eq!(
            keeper.look(&[1], Some(1), true, true, 1.),
            Some(Change::Lost)
        );
        let next = wait(&mut keeper, &[1], Some(1), true, 1.);
        assert_eq!(next.1, Change::On(1));
        // One that was small stays small.
        let mut keeper = opened();
        keeper.look(&BOTH, Some(4), false, true, 0.5);
        assert_eq!(
            keeper.look(&[1], Some(1), false, true, 1.),
            Some(Change::Lost)
        );
        let next = wait(&mut keeper, &[1], Some(1), false, 1.);
        assert_eq!(next.1, Change::On(1));
    }
    #[test]
    fn a_window_that_is_nowhere_is_fetched_and_nothing_is_asked_for_ever() {
        let mut keeper = opened();
        assert_eq!(keeper.look(&[1], None, false, true, 1.), Some(Change::Lost));
        let (mut now, mut what) = wait(&mut keeper, &[1], None, false, 1.);
        assert_eq!(what, Change::Fill(1));
        // It is there now, but macOS does not make it full.
        let mut asked = 1;
        while what != Change::On(1) {
            (now, what) = wait(&mut keeper, &[1], Some(1), false, now);
            asked += u32::from(what == Change::Fill(1));
        }
        assert_eq!(asked, TRIES);
        assert_eq!(keeper.look(&[1], Some(1), false, true, now + 9.), None);
    }
    #[test]
    fn behind_a_question_of_macos_the_window_waits_however_long_that_takes() {
        let mut keeper = opened();
        assert_eq!(
            keeper.look(&[1], Some(1), false, false, 1.),
            Some(Change::Lost)
        );
        for i in 0..400 {
            let now = 1.25 + f64::from(i) * 0.25;
            assert_eq!(keeper.look(&[1], Some(1), false, false, now), None);
        }
        assert_eq!(
            wait(&mut keeper, &[1], Some(1), false, 101.).1,
            Change::Fill(1)
        );
    }
    #[test]
    fn macos_own_questions_are_known_by_name() {
        for name in [
            "UserNotificationCenter",
            "SecurityAgent",
            "loginwindow",
            "LocalAuthentication.UIAgent",
            "NetAuthAgent",
        ] {
            assert!(is_question(&format!("com.apple.{name}")));
        }
        assert!(!is_question("com.apple.finder") && !is_question("com.google.Chrome"));
    }
    #[test]
    fn a_match_that_opened_small_behind_another_app_fills_the_screen_later() {
        let mut keeper = Keeper::default();
        for i in 0..100 {
            let now = f64::from(i) * 0.25;
            assert_eq!(keeper.look(&BOTH, Some(4), false, false, now), None);
        }
        // Somebody presses a button, and Halo comes to the front.
        let (at, what) = wait(&mut keeper, &BOTH, Some(4), false, 25.);
        assert_eq!(what, Change::Fill(4));
        let next = wait(&mut keeper, &BOTH, Some(4), true, at);
        assert_eq!(next.1, Change::On(4));
        // Its screen went before the first look, and macOS left it small on the other one.
        let mut keeper = Keeper::default();
        assert_eq!(keeper.look(&[1], Some(1), false, true, 0.), None);
        let next = wait(&mut keeper, &[1], Some(1), false, 0.);
        assert_eq!(next.1, Change::Fill(1));
    }

    /// What a match does in three seconds, and when. `front` says what is in front, `gives` when macOS says yes.
    fn rises(front: impl Fn(f64) -> Front, gives: f64) -> Vec<(Rising, f64)> {
        let mut rise = Rise::default();
        let turns = (0..375).map(|n| f64::from(n) * 0.008);
        let what = turns.map(|now| (rise.look(now >= gives, front(now), now), now));
        what.filter(|(what, _)| *what != Rising::Wait).collect()
    }
    #[test]
    fn a_match_from_the_lobby_is_in_front_at_once_and_asks_until_it_is() {
        let all = rises(|_| Front::Halo, 0.02);
        assert_eq!(all[0], (Rising::Ask, 0.));
        assert!(all.len() == 2 && all[1].0 == Rising::There, "{all:?}");
        // The lobby agrees late.
        let all = rises(|_| Front::Halo, 0.35);
        let asked = all.iter().filter(|(what, _)| *what == Rising::Ask).count();
        assert!(asked == 4 && all.last().unwrap().0 == Rising::There);
        // macOS never does. It ends some time, and the match's own menu opens.
        let all = rises(|_| Front::Halo, 99.);
        assert_eq!(all.len() as u32, Rise::TRIES + 1);
        assert_eq!(all.last().unwrap().0, Rising::Behind);
    }
    #[test]
    fn a_match_never_takes_the_front_from_another_app() {
        let all = rises(|_| Front::Other, 99.);
        assert!(all.len() == 1 && all[0].0 == Rising::Behind, "{all:?}");
        // One that macOS shows for an instant, while another program ends, is none.
        let all = rises(
            |now| if now < 0.1 { Front::Other } else { Front::Halo },
            0.2,
        );
        assert_eq!(all[0].0, Rising::Ask);
        assert_eq!(all.last().unwrap().0, Rising::There);
    }
    #[test]
    fn behind_a_question_of_macos_a_match_waits_and_then_comes() {
        let asks = |now| {
            if now < 2. {
                Front::Question
            } else {
                Front::Halo
            }
        };
        let all = rises(asks, 2.05);
        assert_eq!(all[0].0, Rising::Ask);
        assert!(all[0].1 >= 2. && all.last().unwrap().0 == Rising::There);
    }
    const fn at(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }
    #[test]
    fn a_matchs_window_fills_whatever_screen_it_is_put_on() {
        let (tv, mac) = (at(0., 0., 1920., 1080.), at(-1312., 0., 1312., 848.));
        let mut cover = Cover::default();
        assert!(!cover.is_due(tv, tv));
        // Magnet puts half a window on the other screen.
        assert!(cover.is_due(mac, at(-1312., 0., 656., 848.)));
        assert!(!cover.is_due(mac, mac));
        let kept = at(-1312., 0., 1312., 822.);
        let asked = (0..100).filter(|_| cover.is_due(mac, kept)).count();
        assert_eq!(asked, 1);
    }
    #[test]
    fn the_key_goes_from_screen_to_screen_and_no_picture_lies_under_the_camera() {
        let (tv, mac) = (at(0., 0., 1920., 1080.), at(-1312., 0., 1312., 848.));
        let all = [(4, tv), (1, mac)];
        assert_eq!(next_screen(&all, Some(4)), Some(mac));
        assert_eq!(next_screen(&all, Some(1)), Some(tv));
        assert_eq!(next_screen(&all[..1], Some(4)), Some(tv));
        assert_eq!(next_screen(&[], None), None);
        assert_eq!(below_the_camera(tv.size, 0.), tv);
        assert_eq!(below_the_camera(mac.size, 26.), at(0., 0., 1312., 822.));
    }
}
