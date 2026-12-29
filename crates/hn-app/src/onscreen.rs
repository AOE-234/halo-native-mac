//! A match on the screen: which one it goes to, its window, and what happens when that screen goes.
use crate::{bar::menu_bar, note, options::Options, pause::Pause, play::HZ};
use hn_abi::{HostError, HostResult};
use hn_audio::device::{self, State};
use hn_present::{
    GameWindow, MetalPresenter, Screen,
    screens::{self, ARRIVES, Arrival, Change, Keeper},
};
use objc2_app_kit::NSApplication;
use std::time::{Duration, Instant};

/// The match prints this and macOS' number of its screen when that is another one. The menu comes back there.
const ON: &str = "[app] on screen ";

/// What a line of a match says about its screen.
pub fn named(line: &str) -> Option<u32> {
    line.strip_prefix(ON)?.parse().ok()
}

/// What the menu knows about the sound, for a match.
pub fn sound() -> Option<hn_menu::Sound> {
    let state = device::state()?;
    Some(hn_menu::Sound {
        screen: state.screen.map(|s| s.name),
        speakers: state.speakers,
        free: state.free,
        mac: state.mac,
    })
}
/// The match goes on with that, on the screen it goes to.
pub fn hear(o: &Options) {
    let Some(output) = o.request.as_ref().map(|r| r.output.clone()) else {
        return;
    };
    if let Some(sound) = output.sound.filter(|_| !o.uses_silent_audio()) {
        let named = sound.screen.map(|name| device::Screen {
            name,
            ..Default::default()
        });
        device::go_on(State {
            screen: output.screen.map_or(named, monitor),
            speakers: sound.speakers,
            free: sound.free,
            mac: sound.mac,
        });
    }
}
/// This screen, if it is a monitor or television. Main thread only.
pub fn monitor(screen: u32) -> Option<device::Screen> {
    let (name, model) = screens::outside(objc2::MainThreadMarker::new()?, screen)?;
    Some(device::Screen { name, model })
}

/// What the player has set.
pub fn wants_speakers(window: &hn_menu::ui::Window) -> bool {
    window.desk.borrow().front.room().plan.options.speakers
}

/// Where the menu is. Its sound goes along, and a television that comes just after the start gets both.
pub struct Place {
    began: Instant,
    arrival: Arrival,
    /// The screen the sound knows of. Its name may come late, so it is looked up again for a while.
    named: Option<u32>,
    until: f64,
    next: f64,
}
impl Place {
    pub fn new(screen: Option<u32>) -> Self {
        Self {
            began: Instant::now(),
            arrival: Arrival::new(screen),
            named: screen,
            until: ARRIVES,
            next: 0.,
        }
    }
    pub fn look(&mut self, window: &hn_menu::ui::Window, playing: bool) {
        let now = self.began.elapsed().as_secs_f64();
        let find = || match screens::first(objc2::MainThreadMarker::new()?) {
            (screen, Some(_)) => screen,
            _ => None,
        };
        if let Some(screen) = self.arrival.look(window.display(), playing, now, find) {
            window.put_on(screen);
        }
        if window.display() != self.named {
            (self.named, self.until, self.next) = (window.display(), now + ARRIVES, now);
        }
        if (self.next..=self.until).contains(&now) {
            self.next = now + 1.;
            device::on_screen(self.named.and_then(monitor));
        }
        device::use_speakers(wants_speakers(window));
    }
}

/// Looks after the window of a match.
pub struct Watch {
    keeper: Keeper,
    looked: Option<Instant>,
}
impl Watch {
    pub fn new() -> Self {
        Self {
            keeper: Keeper::default(),
            looked: None,
        }
    }
    /// Four times a second. When the screen goes, the players' menu opens: nobody can see the game for a moment.
    pub fn look(&mut self, window: Option<&GameWindow>, pause: Option<&Pause>) {
        let Some(window) = window else { return };
        window.rise();
        let due = |at: Instant| at.elapsed() > Duration::from_millis(250);
        if !self.looked.is_none_or(due) {
            return;
        }
        self.looked = Some(Instant::now());
        match window.mind(&mut self.keeper) {
            Some(Change::On(screen)) => {
                println!("{ON}{screen}");
                device::on_screen(monitor(screen));
            }
            Some(Change::Lost) => {
                device::on_screen(None);
                note("the screen has gone");
                if let Some(pause) = pause.filter(|p| !p.is_open() && !p.is_loading()) {
                    pause.press_escape();
                }
            }
            Some(Change::Fill(_)) => note("the window fills the screen that is left"),
            None => {}
        }
    }
}

/// A match that comes over the lobby's page is not seen before its first picture is on the glass. Then the lobby may go.
#[derive(Default)]
pub struct Unveil {
    drawn: Option<f64>,
    done: bool,
}
impl Unveil {
    /// macOS says a moment later what was on the glass, and never of a window that lies behind another app's.
    const LATEST: f64 = 0.5;

    /// For every turn. True once. `shown`: a picture was on the glass. `drawn`: the game has made some.
    pub fn look(&mut self, shown: bool, drawn: bool, now: f64) -> bool {
        if self.done {
            return false;
        }
        let since = drawn.then(|| *self.drawn.get_or_insert(now));
        self.done = shown || since.is_some_and(|since| now - since >= Self::LATEST);
        self.done
    }
}

#[cfg(test)]
#[test]
fn the_lobby_goes_when_the_match_is_on_the_glass_and_not_before() {
    let goes = |shown: f64, drawn: f64| {
        let mut unveil = Unveil::default();
        let turns = (0..500).map(|n| f64::from(n) / 100.);
        let times = turns.filter(|now| unveil.look(*now >= shown, *now >= drawn, *now));
        times.collect::<Vec<_>>()
    };
    assert_eq!(goes(1.05, 1.), [1.05]);
    // Behind another app nothing gets to the glass, and the lobby must not wait for ever.
    let hidden = goes(99., 1.);
    assert!(
        hidden.len() == 1 && (1.5..1.52).contains(&hidden[0]),
        "{hidden:?}"
    );
    assert!(goes(99., 99.).is_empty(), "it still loads");
}

/// A match that was left still ends behind the lobby. It has nothing to show any more, so its window and its place in the
/// Dock go. Not before the lobby, or whatever the players chose, is really in front: else the desktop would be seen.
#[derive(Default)]
pub struct Farewell {
    since: Option<f64>,
    gone: bool,
}
impl Farewell {
    /// So long the lobby is in front first. It lies over the match at once.
    const AFTER: f64 = 0.1;

    /// The window has gone.
    pub fn is_over(&self) -> bool {
        self.gone
    }
    /// For every turn after the lobby was told to come. True once, when it is time.
    pub fn look(&mut self, other_in_front: impl FnOnce() -> bool, now: f64) -> bool {
        if self.gone {
            return false;
        }
        if !other_in_front() {
            self.since = None;
            return false;
        }
        self.gone = now - *self.since.get_or_insert(now) >= Self::AFTER;
        self.gone
    }
}

#[cfg(test)]
#[test]
fn a_match_that_was_left_goes_away_once_the_lobby_has_the_screen() {
    // When it goes, with the lobby in front between these two moments.
    let goes = |from: f64, to: f64| {
        let mut farewell = Farewell::default();
        let turns = (0..3000).map(|n| f64::from(n) / 100.);
        let times = turns.filter(|now| farewell.look(|| (from..to).contains(now), *now));
        times.collect::<Vec<_>>()
    };
    let at = goes(0.2, 30.);
    assert!(at.len() == 1 && (0.3..0.35).contains(&at[0]), "{at:?}");
    // The lobby does not get the front, or only for a moment: the desktop must not be seen.
    assert!(goes(30., 30.).is_empty() && goes(0.2, 0.28).is_empty());
}

/// The screen a match goes to. The menu's matches go to the menu's own one as it is, and the layer fits their picture
/// into it. A match from words draws every dot of a screen of [`HZ`] itself.
pub fn screen(o: &Options) -> HostResult<Screen> {
    let main = main_thread()?;
    let s = &o.table.settings;
    let screen = if let Some(request) = &o.request {
        Screen::numbered(main, request.output.screen)?
    } else if o.exact_size {
        Screen::exact(main, s.width, s.height, HZ)?
    } else {
        Screen::find(main, s.width, s.height, HZ)?
    };
    note(&format!("screen: {}", screen.about));
    Ok(screen)
}

fn main_thread() -> HostResult<objc2::MainThreadMarker> {
    objc2::MainThreadMarker::new()
        .ok_or_else(|| HostError("the window belongs to the main thread".into()))
}

pub fn open_window(
    o: &Options,
    screen: &Screen,
    presenter: &MetalPresenter,
) -> HostResult<GameWindow> {
    let layer = presenter
        .layer()
        .ok_or_else(|| HostError("the presenter has no layer".into()))?;
    let kind = match o.request {
        Some(_) => o.screen_mode,
        None => screen.covering(o.screen_mode),
    };
    if kind.over() && o.request.is_some() {
        let main = main_thread()?;
        menu_bar(&NSApplication::sharedApplication(main), main);
    }
    let window = GameWindow::open(screen, &layer, kind, "Halo Native")?;
    let (width, height) = window.pixels();
    let s = &o.table.settings;
    note(&format!(
        "window: {width} x {height} of macOS' dots, {}, the game draws {} x {}",
        match window.is_over_the_lobby() {
            true => "over the lobby",
            false => "borderless",
        },
        s.width,
        s.height
    ));
    // What the log of a match from words says about a screen has to be true of every dot.
    if o.request.is_none() && (width, height) != screen.set {
        return Err(HostError(format!(
            "the window does not cover the screen's {} x {}",
            screen.set.0, screen.set.1
        )));
    }
    Ok(window)
}

#[cfg(test)]
#[test]
fn the_menu_reads_where_the_match_was_last() {
    assert_eq!(named("[app] on screen 4"), Some(4));
    assert_eq!(named("[app] on screen x"), None);
    assert_eq!(named("[app] the match has the screen"), None);
}
