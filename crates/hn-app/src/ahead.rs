//! The match that loads while the players still choose. The lobby starts it when their choice has not changed for a
//! while; pressing Play only lets it go.
//!
//! **The match's side** is [`Waiting`]: `play --ahead` loads as always, but shows nothing, opens no sound, touches no
//! controller and has no place in the Dock. What the engine writes goes into a copy ([`hn_mcc::ahead::Aside`]). Before the
//! first step of play it says [`STANDS`] and waits. Then the lobby stops the whole program with `SIGSTOP`, so that it
//! costs no time at all, and only its memory. For Play the lobby lets it run and sends the request as it is by then, in
//! one line. If the input ends, the lobby is gone or wants another match, and so does this one.
//!
//! **What may still change** is what the engine has not read: who holds which controller and how they like it, the sound
//! and the screen. Everything else makes another match of it ([`loads_alike`]).
use crate::{
    helpers, left_out, live,
    lobby::{Helper, end_at_once, match_command},
    note,
    options::Options,
    spare::Spare,
};
use hn_abi::{HostError, HostResult, stop};
use hn_mcc::{Folders, ahead};
use hn_menu::LaunchRequest;
use std::{
    io::BufRead,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    thread::JoinHandle,
    time::Duration,
};

/// The match prints this when it is loaded and waits.
pub const STANDS: &str = "[app] the match is loaded and waits";
/// The exit code of a match that was loaded ahead and cannot be played as it is. Nothing was played or written. The lobby
/// starts it again in the ordinary way.
pub const VOID: i32 = 81;

/// Would the engine load the same for both? Only for what the engine never hears of the answer may be yes, so whatever is
/// new in a request counts as another match.
pub fn loads_alike(a: &LaunchRequest, b: &LaunchRequest) -> bool {
    let plain = |request: &LaunchRequest| {
        let mut r = request.clone();
        // Ours: `hn_audio::set_user_volume`, and the engine always plays at 100.
        r.volume = None;
        r.output = Default::default();
        for p in &mut r.players {
            // Ours: `live::Seats`. The engine knows the players by their numbers, and their teams.
            (p.controller, p.twin, p.kind) = (0, 0, None);
            p.name.clear();
            p.ids.clear();
            p.style = Default::default();
        }
        r
    };
    plain(a) == plain(b)
}

/// What the match hears from the lobby.
enum Word {
    Play(String),
    /// Nobody will say anything any more.
    Gone,
}

pub struct Waiting {
    words: Receiver<Word>,
    aside: Arc<ahead::Aside>,
}

impl Waiting {
    /// Before anything of the match is opened. The lobby has made the aside.
    pub fn begin(o: &Options, engine: &str) -> HostResult<Self> {
        hn_audio::device::hold(true);
        let aside = Arc::new(Self::aside(o, engine)?);
        let moves = aside.clone();
        ahead::shut(hn_win32::stand_still, move || {
            if let Err(e) = moves.move_in() {
                note(&format!("this match cannot be played: {e}"));
                stop(VOID, "loaded ahead for nothing");
            }
        });
        let (sender, words) = channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let word = match std::io::stdin().lock().read_line(&mut line) {
                Ok(n) if n > 0 && line.ends_with('\n') => Word::Play(line),
                _ => Word::Gone,
            };
            let _ = sender.send(word);
        });
        Ok(Self { words, aside })
    }
    /// The copies, and which files the match reads. Before it reads them.
    fn aside(o: &Options, engine: &str) -> HostResult<ahead::Aside> {
        let asked = o.request.as_ref();
        let read: Vec<PathBuf> = asked
            .and_then(|r| r.resume.clone())
            .into_iter()
            .chain(o.resume.clone())
            .chain(
                asked
                    .and_then(|r| r.layout.as_ref())
                    .filter(|name| name.starts_with("Creations/"))
                    .map(|name| o.folders.private.join(name)),
            )
            .collect();
        ahead::Aside::new(&o.folders.private, engine, &read)
    }
    /// The engine's folders, until it plays.
    pub fn folders(&self, folders: Folders) -> Folders {
        folders.aside(self.aside.clone())
    }

    /// Comes back when somebody has pressed Play, whether the match is loaded by then or not. `has_ended`: the engine has
    /// given up meanwhile. The program ends here if nobody plays. The engine's threads are there, so it is `stop` in
    /// every case.
    ///
    /// `is_there`: all graphics files are open. The engine loads while threads still open them, and a match that would wait
    /// for them after Play is not loaded.
    pub fn wait(
        self,
        o: &Options,
        is_there: impl Fn() -> bool,
        has_ended: impl Fn() -> Option<String>,
    ) -> Options {
        let is_loaded = || ahead::is_standing() && is_there();
        let mut told = false;
        let line = loop {
            match self.words.recv_timeout(Duration::from_millis(5)) {
                Ok(Word::Play(line)) => break line,
                Ok(Word::Gone) | Err(RecvTimeoutError::Disconnected) => {
                    stop(0, "nobody plays this match")
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(why) = has_ended() {
                note(&format!("the match ended while it loaded ahead: {why}"));
                stop(VOID, "loaded ahead for nothing");
            }
            if !told && is_loaded() {
                told = true;
                println!("{STANDS}");
            }
        };
        match self.now(o, line.trim_end()) {
            Ok(o) => {
                note(match is_loaded() {
                    true => "Play: the match is loaded already",
                    false => "Play: the match loads already",
                });
                hn_audio::device::hold(false);
                o
            }
            Err(e) => {
                note(&format!("this match cannot be played: {e}"));
                stop(VOID, "loaded ahead for nothing")
            }
        }
    }
    /// The options as they are now that somebody plays.
    fn now(&self, o: &Options, line: &str) -> HostResult<Options> {
        if !self.aside.is_still_true() {
            return Err(HostError("a file was changed meanwhile".into()));
        }
        let Some(before) = &o.request else {
            return Ok(o.clone());
        };
        let request = LaunchRequest::from_json(line).map_err(HostError)?;
        if !loads_alike(before, &request) {
            return Err(HostError("it is another match".into()));
        }
        // The pictures were made for it.
        let hz = |r: &LaunchRequest| live::display(r.output.screen).hz;
        if o.window && hz(before) != hz(&request) {
            return Err(HostError("the screen is another one".into()));
        }
        o.with(&request).map_err(HostError)
    }
}

// --- The lobby's side ---

/// The choice and the players' hands have to rest for so many seconds before a match is loaded.
const REST: f64 = 2.;
/// After so many seconds without a press nobody is about to play. The memory is given back until somebody comes.
const NOBODY: f64 = 300.;
/// So many seconds after the Mac was short of memory it is not tried again.
const SHORT: f64 = 300.;

/// Why no match may be loaded ahead now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// Nobody can start one now: a match runs or ends, the lobby is not in front, a page is missing.
    NotNow,
    Battery,
    /// macOS says that memory runs short.
    Memory,
}

/// What to do with the match ahead.
#[derive(Debug, PartialEq)]
enum Do {
    Nothing,
    Load(Box<LaunchRequest>),
    End(&'static str),
}

/// Decides when a match is loaded ahead. It starts and ends nothing itself.
#[derive(Default)]
struct Plan {
    wanted: Option<LaunchRequest>,
    since: f64,
    /// The one that is loaded, or loads.
    there: Option<LaunchRequest>,
    /// These stopped while they loaded ahead. They start in the ordinary way.
    failed: Vec<LaunchRequest>,
    /// Not before this.
    again: f64,
}
impl Plan {
    /// `wanted`: what the next press would start, and for how long nobody has touched anything.
    fn look(&mut self, now: f64, wanted: Option<(LaunchRequest, f64)>, may: Result<(), No>) -> Do {
        let end = |why| match self.there {
            Some(_) => Do::End(why),
            None => Do::Nothing,
        };
        if let Err(no) = may {
            self.wanted = None;
            if no == No::Memory {
                self.again = now + SHORT;
            }
            return end(match no {
                No::NotNow => "the lobby is not in front, or a match runs",
                No::Battery => "the Mac runs on its battery",
                No::Memory => "the Mac needs the memory",
            });
        }
        let Some((wanted, untouched)) = wanted else {
            self.wanted = None;
            return end("nobody can play now");
        };
        if !self
            .wanted
            .as_ref()
            .is_some_and(|w| loads_alike(w, &wanted))
        {
            self.since = now;
        }
        let same = self.there.as_ref().map(|there| loads_alike(there, &wanted));
        self.wanted = Some(wanted.clone());
        match same {
            Some(false) => Do::End("another match was chosen"),
            Some(true) if untouched >= NOBODY => Do::End("nobody is there"),
            Some(true) => Do::Nothing,
            None => {
                let rests = now - self.since >= REST && (REST..NOBODY).contains(&untouched);
                let failed = self.failed.iter().any(|f| loads_alike(f, &wanted));
                match rests && !failed && now >= self.again {
                    true => Do::Load(Box::new(wanted)),
                    false => Do::Nothing,
                }
            }
        }
    }
}

struct Loaded {
    helper: Helper,
    log: PathBuf,
    stands: bool,
}
/// The match that the lobby has loaded ahead.
pub struct Ahead {
    /// How many matches there were, for the scripts of the checks.
    pub epoch: usize,
    private: PathBuf,
    plan: Plan,
    spare: Spare,
    loaded: Option<Loaded>,
    /// Takes away what the last one has left. No other is loaded meanwhile.
    clearing: Option<JoinHandle<()>>,
    /// Something may be there to take away, also from a lobby that was ended by force.
    dirty: bool,
}

/// Sends `signal` to the whole match.
fn tell(helper: &Helper, signal: libc::c_int) {
    // SAFETY: its own process group, whose first program is our child and was not waited for.
    unsafe { libc::kill(-(helper.id() as libc::pid_t), signal) };
}
/// The match gets what the lobby leaves over, of the processor and of the disk, or as much as any other program.
fn give_way(helper: &Helper, gives_way: bool) {
    let how = if gives_way { libc::PRIO_DARWIN_BG } else { 0 };
    // SAFETY: two numbers. It is documented in `man setpriority`.
    unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, helper.id(), how) };
}

impl Ahead {
    pub fn new(private: &Path) -> Self {
        Self {
            epoch: 0,
            private: private.into(),
            plan: Plan::default(),
            spare: Spare::watch(),
            loaded: None,
            clearing: None,
            dirty: true,
        }
    }
    fn aside(&self) -> PathBuf {
        self.private.join(ahead::ASIDE)
    }

    /// A few times a second. `free`: the lobby is in front and no match is there, not even one that still ends.
    pub fn look(
        &mut self,
        o: &Options,
        now: f64,
        free: bool,
        wanted: impl FnOnce() -> Option<(LaunchRequest, f64)>,
    ) {
        self.listen();
        if self.clearing.as_ref().is_some_and(JoinHandle::is_finished) {
            self.clearing = None;
        }
        if free && self.dirty && self.loaded.is_none() && self.clearing.is_none() {
            self.clear(None);
        }
        let may = match free {
            false => Err(No::NotNow),
            true => self.spare.is_there(),
        };
        let wanted = may.ok().and_then(|()| wanted());
        match self.plan.look(now, wanted, may) {
            Do::Nothing => {}
            Do::End(why) => self.end(why),
            // The next look tries again.
            Do::Load(_) if self.clearing.is_some() => {}
            Do::Load(request) => {
                self.plan.there = Some((*request).clone());
                self.dirty = true;
                match self.load(o, &request) {
                    Ok(loaded) => self.loaded = Some(loaded),
                    Err(e) => self.fail(&e.0),
                }
            }
        }
    }
    fn load(&self, o: &Options, request: &LaunchRequest) -> HostResult<Loaded> {
        let folder = self.aside();
        let named = |e: std::io::Error| HostError(format!("{}: {e}", folder.display()));
        // Not in one that is there already: a link, or somebody else's.
        std::fs::create_dir(&folder).map_err(named)?;
        let file = folder.join("Match.json");
        std::fs::write(&file, request.to_json().map_err(HostError)?).map_err(named)?;
        let log = folder.join("Match.log");
        let mut command = match_command(o, self.epoch, &file)?;
        command.arg("--ahead");
        let helper = Helper::start_ahead(helpers::mine(&mut command), &log)?;
        give_way(&helper, true);
        Ok(Loaded {
            helper,
            log,
            stands: false,
        })
    }

    /// What the match says. One that is loaded is stopped, and one that has ended is not spoken of.
    fn listen(&mut self) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        match loaded.helper.listen() {
            Ok((lines, None)) => {
                if !loaded.stands && lines.iter().any(|l| l == STANDS) {
                    loaded.stands = true;
                    tell(&loaded.helper, libc::SIGSTOP);
                }
            }
            Ok((_, Some(code))) => {
                // Its file is gone with the next one.
                if !matches!(code, 0 | VOID)
                    && let Some(request) = &self.plan.there
                {
                    crate::lobby::keep_log(&loaded.log, &request.game);
                    left_out::collect(&loaded.log, &self.private);
                }
                self.fail(&format!("it ended with {code}"));
            }
            Err(e) => self.fail(&e.0),
        }
    }
    /// Nobody hears of it. Play starts this match in the ordinary way.
    fn fail(&mut self, why: &str) {
        eprintln!("lobby: a match could not be loaded ahead: {why}");
        self.plan.failed.extend(self.plan.there.take());
        let loaded = self.loaded.take();
        self.clear(loaded.map(|l| l.helper));
    }
    fn end(&mut self, why: &str) {
        println!("[lobby] the match ahead is given up: {why}");
        self.plan.there = None;
        if let Some(loaded) = self.loaded.take() {
            self.clear(Some(loaded.helper));
        }
    }
    /// Beside the lobby: a program of some gigabytes takes a moment to end.
    fn clear(&mut self, helper: Option<Helper>) {
        let (private, before) = (self.private.clone(), self.clearing.take());
        self.dirty = false;
        let helper = helper.map(end_at_once);
        self.clearing = Some(std::thread::spawn(move || {
            if let Some(before) = before {
                let _ = before.join();
            }
            if let Some(helper) = helper {
                helper.wait();
            }
            match ahead::clear(&private) {
                Ok(None) => {}
                Ok(Some(kept)) => eprintln!(
                    "lobby: a match could not take its files over completely; what was there before is kept in {}",
                    kept.display()
                ),
                Err(e) => eprintln!("lobby: what a match left behind stays where it is: {e}"),
            }
        }));
    }

    /// Somebody has pressed Play. Gives the match if it is the one that is there, loaded or not: it goes on at once.
    pub fn play(&mut self, request: &LaunchRequest, log: &Path) -> Option<Helper> {
        self.listen();
        let alike = |there: &LaunchRequest| loads_alike(there, request);
        if !self.plan.there.as_ref().is_some_and(alike) {
            if self.loaded.is_some() {
                self.end("another match was started");
            }
            return None;
        }
        let mut loaded = self.loaded.take()?;
        self.plan.there = None;
        let line = serde_json::to_string(request).ok()?;
        give_way(&loaded.helper, false);
        tell(&loaded.helper, libc::SIGCONT);
        let told = loaded.helper.tell(&line);
        // It goes on writing in the same file, by its new name.
        if let Err(e) = told.and_then(|()| std::fs::rename(&loaded.log, log)) {
            eprintln!("lobby: the match ahead does not hear: {e}");
            self.clear(Some(loaded.helper));
            return None;
        }
        // Its folder is in use until it has ended.
        self.dirty = true;
        println!(
            "[lobby] the match ahead is played, {}",
            if loaded.stands { "loaded" } else { "loading" }
        );
        Some(loaded.helper)
    }
}
impl Drop for Ahead {
    fn drop(&mut self) {
        if let Some(loaded) = self.loaded.take() {
            self.clear(Some(loaded.helper));
        }
        if let Some(clearing) = self.clearing.take() {
            let _ = clearing.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{fs, process::Command, time::Instant};

    fn request() -> LaunchRequest {
        let player = |n: usize, y: u8| {
            json!({"controller": n, "name": format!("Xbox {n}"), "twin": 0, "ids": [format!("id{n}")], "team": n,
                "view": {"x": 0, "y": y, "width": 2, "height": 1}, "style": {}})
        };
        let text = json!({"kind": "match", "game": "halo3", "mode": 3, "map": 81, "insertion": 0, "mission": -1,
            "difficulty": 1, "skulls": 0, "variant": "game_variants/slayer.bin", "layout": null,
            "players": [player(0, 0), player(1, 1)],
            "picture": {"width": 1920, "height": 1080, "hz": 120, "quality": 2, "fieldOfView": 90}, "volume": 70,
            "collection": "/game", "private": "/private", "film": null, "resume": null,
            "output": {"screen": 1, "sound": null}});
        LaunchRequest::from_json(&text.to_string()).unwrap()
    }
    /// The same with one thing changed, by its place in the JSON.
    fn with(place: &str, new: Value) -> LaunchRequest {
        let mut all = serde_json::to_value(request()).unwrap();
        let at = all.pointer_mut(place);
        *at.unwrap_or_else(|| panic!("no {place}")) = new;
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn only_what_the_engine_never_hears_may_change_after_loading() {
        for (place, new) in [
            ("/volume", json!(null)),
            ("/volume", json!(5)),
            ("/output/screen", json!(7)),
            ("/players/0/controller", json!(3)),
            ("/players/0/name", json!("DualSense")),
            ("/players/1/twin", json!(1)),
            ("/players/1/ids", json!([])),
            (
                "/players/0/style",
                json!({"invert": true, "classicScope": true}),
            ),
        ] {
            assert!(loads_alike(&request(), &with(place, new)), "{place}");
        }
        for (place, new) in [
            ("/kind", json!("forge")),
            ("/game", json!("halo4")),
            ("/mode", json!(1)),
            ("/map", json!(82)),
            ("/insertion", json!(1)),
            ("/mission", json!(1)),
            ("/difficulty", json!(3)),
            ("/skulls", json!(4)),
            ("/variant", json!("game_variants/other.bin")),
            ("/layout", json!("map_variants/a.mvar")),
            ("/players/1/team", json!(0)),
            ("/players/0/view/width", json!(1)),
            ("/picture/width", json!(3840)),
            ("/picture/hz", json!(60)),
            ("/picture/quality", json!(1)),
            ("/picture/fieldOfView", json!(100)),
            ("/collection", json!("/other")),
            ("/private", json!("/other")),
            ("/resume", json!("/private/Saved games/halo3-81.save")),
        ] {
            assert!(!loads_alike(&request(), &with(place, new)), "{place}");
        }
        // Somebody joins late, or leaves.
        let mut fewer = request();
        fewer.players.pop();
        assert!(!loads_alike(&request(), &fewer));
        assert!(!loads_alike(&fewer, &request()));
    }

    const FINE: Result<(), No> = Ok(());
    /// Looks ten times a second from `from` on, untouched since `touched`. Gives the first thing to do and when.
    fn until(
        plan: &mut Plan,
        wanted: &LaunchRequest,
        from: f64,
        touched: f64,
        to: f64,
    ) -> (f64, Do) {
        let mut now = from;
        while now < to {
            match plan.look(now, Some((wanted.clone(), now - touched)), FINE) {
                Do::Nothing => now += 0.1,
                done => return (now, done),
            }
        }
        (now, Do::Nothing)
    }
    fn loaded(wanted: &LaunchRequest) -> Plan {
        Plan {
            there: Some(wanted.clone()),
            wanted: Some(wanted.clone()),
            ..Plan::default()
        }
    }

    #[test]
    fn a_match_is_loaded_when_the_choice_has_rested() {
        let mut plan = Plan::default();
        let (at, done) = until(&mut plan, &request(), 0., 0., 60.);
        assert_eq!(done, Do::Load(Box::new(request())));
        assert!((REST..REST + 0.3).contains(&at), "{at}");
        // Somebody moves through the maps, one a second, and then only over the page.
        let mut plan = Plan::default();
        for n in 0..20 {
            let (map, from) = (with("/map", json!(100 + n)), f64::from(n));
            assert_eq!(until(&mut plan, &map, from, from, from + 1.).1, Do::Nothing);
        }
        for n in 20..40 {
            let from = f64::from(n);
            assert_eq!(
                until(&mut plan, &request(), from, from, from + 1.).1,
                Do::Nothing
            );
        }
        assert!(matches!(
            until(&mut plan, &request(), 40., 39., 50.).1,
            Do::Load(_)
        ));
    }

    #[test]
    fn another_choice_a_late_player_or_nobody_at_all_ends_it() {
        let mut third = request();
        third.players.push(third.players[0].clone());
        for other in [with("/map", json!(82)), third] {
            let mut plan = loaded(&request());
            assert_eq!(until(&mut plan, &request(), 0., 0., 9.).1, Do::Nothing);
            assert!(matches!(
                until(&mut plan, &other, 9., 9., 9.5).1,
                Do::End(_)
            ));
            // And only then, with the same rest as before, the new one.
            plan.there = None;
            let (at, done) = until(&mut plan, &other, 9., 9., 20.);
            assert_eq!(done, Do::Load(Box::new(other)));
            assert!(at >= 9. + REST);
        }
        // Another controller changes nothing.
        let mut plan = loaded(&request());
        let other = with("/players/0/controller", json!(2));
        assert_eq!(until(&mut plan, &other, 0., 0., 9.).1, Do::Nothing);
        // They have all gone, or their controllers have.
        assert!(matches!(plan.look(10., None, FINE), Do::End(_)));
        // They are there, and do something else: after a while it goes, and stays away until somebody comes.
        let mut plan = loaded(&request());
        let (at, done) = until(&mut plan, &request(), 0., 0., 1000.);
        assert!(matches!(done, Do::End(_)) && (NOBODY..NOBODY + 1.).contains(&at));
        plan.there = None;
        assert_eq!(until(&mut plan, &request(), at, 0., 2000.).1, Do::Nothing);
        assert!(matches!(
            until(&mut plan, &request(), 2000., 2000., 2010.).1,
            Do::Load(_)
        ));
    }

    #[test]
    fn the_battery_and_other_programs_come_first() {
        let rested = || Some((request(), REST + 1.));
        for no in [No::Battery, No::Memory, No::NotNow] {
            let mut plan = loaded(&request());
            assert!(
                matches!(plan.look(10., rested(), Err(no)), Do::End(_)),
                "{no:?}"
            );
            plan.there = None;
            assert_eq!(plan.look(20., rested(), Err(no)), Do::Nothing);
            // It is over. After memory was short it is not tried again at once, or the two would take turns.
            let (at, done) = until(&mut plan, &request(), 21., 21., 21. + NOBODY - 1.);
            match no {
                No::Memory => assert_eq!(done, Do::Nothing),
                _ => assert!(matches!(done, Do::Load(_)) && at < 24.),
            }
        }
    }

    #[test]
    fn a_match_that_failed_ahead_is_not_loaded_ahead_again() {
        let mut plan = Plan {
            failed: vec![request()],
            ..Plan::default()
        };
        assert_eq!(until(&mut plan, &request(), 0., 0., 60.).1, Do::Nothing);
        let other = with("/map", json!(82));
        assert_eq!(
            until(&mut plan, &other, 60., 60., 90.).1,
            Do::Load(Box::new(other))
        );
    }

    /// A lobby whose match ahead is a shell, with something in its folder.
    fn lobby(name: &str, words: &str) -> Ahead {
        let private =
            std::env::temp_dir().join(format!("hn-lobby-ahead-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&private);
        fs::create_dir_all(private.join(ahead::ASIDE).join("halo3-2")).unwrap();
        fs::write(private.join("Lobby.json"), "the player's").unwrap();
        let mut lobby = Ahead::new(&private);
        let log = lobby.aside().join("Match.log");
        let mut shell = Command::new("/bin/sh");
        let helper = Helper::start_ahead(shell.args(["-c", words]), &log).unwrap();
        lobby.plan.there = Some(request());
        lobby.dirty = false;
        lobby.loaded = Some(Loaded {
            helper,
            log,
            stands: false,
        });
        lobby
    }
    fn wait_for(what: &str, mut is_so: impl FnMut() -> bool) {
        let began = Instant::now();
        while !is_so() {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn state(pid: u32) -> String {
        let ps = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output();
        String::from_utf8_lossy(&ps.unwrap().stdout).trim().into()
    }
    /// What the match says when it is loaded, and what it does when it hears the request.
    const LOADS: &str =
        "echo '[app] the match is loaded and waits'; read -r line; echo \"heard $line\"; sleep 60";

    #[test]
    fn a_match_that_nobody_plays_leaves_no_trace_and_costs_nothing_until_then() {
        let mut lobby = lobby("trace", LOADS);
        let private = lobby.private.clone();
        let pid = lobby.loaded.as_ref().unwrap().helper.id();
        wait_for("it is never stopped", || {
            lobby.listen();
            state(pid).starts_with('T')
        });
        let began = Instant::now();
        lobby.end("a test");
        assert!(
            began.elapsed() < Duration::from_millis(100),
            "the page waits"
        );
        wait_for("it lives on", || {
            lobby.clearing.as_ref().unwrap().is_finished()
        });
        assert_eq!(state(pid), "");
        let left: Vec<_> = fs::read_dir(&private)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        assert_eq!(left, ["Lobby.json"]);
        // Nor when the lobby itself ends, with the match stopped.
        drop(lobby);
        fs::remove_dir_all(&private).unwrap();
    }

    #[test]
    fn play_lets_the_same_match_go_on_whether_it_is_loaded_or_not() {
        for (name, words, loaded) in [
            ("loaded", LOADS, true),
            (
                "loading",
                "read -r line; echo \"heard $line\"; sleep 60",
                false,
            ),
        ] {
            let mut lobby = lobby(name, words);
            let private = lobby.private.clone();
            let pid = lobby.loaded.as_ref().unwrap().helper.id();
            if loaded {
                wait_for("it is never stopped", || {
                    lobby.listen();
                    state(pid).starts_with('T')
                });
            }
            let log = private.join("Last match.log");
            let now = with("/players/0/controller", json!(3));
            let mut game = lobby.play(&now, &log).expect("the match that is there");
            assert_eq!(game.id(), pid, "not from the beginning");
            let mut heard = None;
            wait_for("it hears nothing", || {
                let lines = game.listen().unwrap().0;
                heard = lines
                    .iter()
                    .find_map(|l| l.strip_prefix("heard ").map(str::to_owned));
                heard.is_some()
            });
            assert_eq!(LaunchRequest::from_json(&heard.unwrap()).unwrap(), now);
            assert!(!state(pid).starts_with('T'));
            assert!(fs::read_to_string(&log).unwrap().contains("heard"));
            assert!(lobby.loaded.is_none() && lobby.plan.there.is_none());
            // Its folder is in use, and is only taken away when no match is there any more.
            assert!(lobby.aside().is_dir() && lobby.dirty);
            drop(game);
            fs::remove_dir_all(&private).unwrap();
        }
    }

    #[test]
    fn a_saved_game_that_is_replaced_while_the_match_reads_it_is_another_match() {
        let private = std::env::temp_dir().join(format!("hn-resumed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&private);
        for folder in ["Saved games", ahead::ASIDE] {
            fs::create_dir_all(private.join(folder)).unwrap();
        }
        let save = private.join("Saved games/halo3-70.save");
        fs::write(&save, "first").unwrap();
        let mut o = Options::read(&["--game".into(), "/g".into()]).unwrap();
        o.folders.private = private.clone();
        let mut asked = request();
        asked.resume = Some(save.clone());
        let line = asked.to_json().unwrap().replace('\n', " ");
        o.request = Some(asked);
        let waiting = Waiting {
            words: channel().1,
            aside: Arc::new(Waiting::aside(&o, "halo3").unwrap()),
        };
        // `play::extra` wants to see that the file was looked at before.
        let read = |o: &Options| crate::play::extra(o, Some(&waiting)).unwrap().saved_game;
        assert_eq!(read(&o).unwrap(), b"first");
        // The folders of the made-up request are not there, which is another reason.
        let changed = || waiting.now(&o, &line).unwrap_err().0 == "a file was changed meanwhile";
        assert!(!changed());
        fs::write(private.join("new"), "other").unwrap();
        fs::rename(private.join("new"), &save).unwrap();
        assert_eq!(read(&o).unwrap(), b"other");
        assert!(changed(), "it goes on from neither");
        fs::remove_dir_all(&private).unwrap();
    }

    #[test]
    fn another_match_than_the_one_that_is_loaded_starts_in_the_ordinary_way() {
        let mut lobby = lobby("other", LOADS);
        let private = lobby.private.clone();
        let pid = lobby.loaded.as_ref().unwrap().helper.id();
        let other = with("/map", json!(82));
        assert!(
            lobby
                .play(&other, &private.join("Last match.log"))
                .is_none()
        );
        wait_for("it lives on", || state(pid).is_empty());
        // One that gives up while it loads is not spoken of, and Play starts the ordinary way.
        let mut lobby = self::lobby("fault", "exit 81");
        wait_for("nobody notices", || {
            lobby.listen();
            lobby.loaded.is_none()
        });
        assert_eq!(lobby.plan.failed, [request()]);
        assert!(
            lobby
                .play(&request(), &private.join("Last match.log"))
                .is_none()
        );
        for private in [private, lobby.private.clone()] {
            let _ = fs::remove_dir_all(private);
        }
    }
}
