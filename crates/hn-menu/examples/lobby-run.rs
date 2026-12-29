//! The lobby without its window, for `checks/SAVES.zsh`: the app's own `Desk`, made-up controllers, and the finished app's
//! own match program, unseen. Exit 0: the first checkpoint outlived everything the players pressed.
//! usage: lobby-run GAME MAP RUN-MATCH STEP...
//!   `play:SECONDS:PLAYERS`      PLAY or PLAY AGAIN, then "Return to lobby"
//!   `continue:SECONDS:PLAYERS`  whatever the cursor stands on after the return, which has to be Continue
//!   `restart:SECONDS`           "Restart match" in the match before, as the lobby carries it out
//! RUN-MATCH is called with REQUEST SECONDS NAME and gives the match's exit code. MENU, COLLECTION and PRIVATE are folders.
//! After the first step its checkpoint is remembered byte for byte. Every later PLAY AGAIN has to save one of its own, or
//! nothing was there that could write over the first. That one has to be there after every later step, and Continue
//! has to go on from exactly that one: all runs are shorter than a minute, and then the first is offered.
use hn_menu::{
    CollectionData, Control, Desk, Device, LaunchRequest, Outcome, Places, Report, Screen, Zone,
};
use std::{
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

/// Every saved game below `folder`, with its bytes.
fn saves(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = vec![];
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(saves(&path));
        } else if path.extension().is_some_and(|e| e == "save") {
            let bytes = std::fs::read(&path).unwrap_or_default();
            found.push((path, bytes));
        }
    }
    found
}

struct Lobby {
    desk: Desk,
    now: f64,
    there: usize,
    private: PathBuf,
    run: String,
    last: Option<LaunchRequest>,
}

impl Lobby {
    fn pads(&mut self, players: usize, buttons: u16) {
        let mut all = vec![Device::default(); players];
        for (place, d) in all.iter_mut().enumerate() {
            (d.place, d.name) = (place, format!("Pad {place}"));
            // Whoever is in already presses nothing.
            d.pad.buttons = if place < self.there { 0 } else { buttons };
        }
        self.desk.pads(&all, self.now);
    }
    /// Exactly these players sit there, and what they pressed to get in is over.
    fn seat(&mut self, players: usize) -> Result<(), String> {
        while self.there > players {
            self.there -= 1;
            let place = self.there;
            self.desk
                .front
                .menu()
                .ok_or("no menu")?
                .act(Zone::Remove(place));
        }
        for (buttons, wait) in [(0, 0.3), (Control::SOUTH, 0.1), (0, 0.1), (0, 2.)] {
            self.now += wait;
            self.pads(players, buttons);
        }
        self.there = players;
        Ok(())
    }
    /// Return on the keyboard, on whatever the cursor stands on.
    fn press(&mut self) -> Result<LaunchRequest, String> {
        self.desk.key(36, false, "");
        self.now += 2.;
        self.pads(self.there, 0);
        let launch = |o| match o {
            Outcome::Launch(request) => Some(request),
            _ => None,
        };
        let mut found = self.desk.take_outcomes().into_iter().filter_map(launch);
        match found.next() {
            Some(request) => Ok(*request),
            None => Err(format!("nothing starts: {}", self.desk.front.room().notice)),
        }
    }
    fn play(&mut self, request: LaunchRequest, seconds: &str, name: &str) -> Result<(), String> {
        let file = self.private.join("Match.json");
        std::fs::write(&file, request.to_json()?).map_err(|e| e.to_string())?;
        let status = Command::new(&self.run)
            .arg(&file)
            .args([seconds, name])
            .status()
            .map_err(|e| format!("{}: {e}", self.run))?;
        self.last = Some(request);
        self.now += 100.;
        self.desk.returned(status.code().unwrap_or(1), self.now);
        self.now += 20.;
        self.pads(self.there, 0);
        status
            .success()
            .then_some(())
            .ok_or(format!("the match ended with {status}"))
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let [game, map, run, steps @ ..] = args else {
        return Err("usage: lobby-run GAME MAP RUN-MATCH STEP...".into());
    };
    let folder = |name: &str| std::env::var(name).map_err(|_| format!("{name} is not set"));
    let (menu, private) = (
        PathBuf::from(folder("MENU")?),
        PathBuf::from(folder("PRIVATE")?),
    );
    let data = CollectionData::load(menu.join("Content.json"))?;
    let places = Places::open(&private, Path::new(&folder("COLLECTION")?))?;
    let screen = Screen {
        width: 1920,
        height: 1080,
        hz: 120,
    };
    let mut lobby = Lobby {
        desk: Desk::new(data, places, screen, 0.),
        now: 1.,
        there: 0,
        private: private.clone(),
        run: run.clone(),
        last: None,
    };
    for report in [Report::WarmUp, Report::Ready] {
        lobby.desk.line(&report.to_line(), 0.)?;
    }
    lobby.desk.press(Zone::SetUp);
    let plan = &mut lobby.desk.front.menu().ok_or("no menu")?.plan;
    let at = plan.data.games.iter().position(|g| g.id == *game);
    plan.change_title(at.ok_or("no such game")?);
    let at = plan.game().modes.iter().position(|m| m.id == "campaign");
    plan.change_mode(at.ok_or("no missions")?);
    let at = plan.maps.iter().position(|m| m.id.to_string() == *map);
    plan.change_map(at.ok_or("no such mission")?);
    plan.options.volume = 0;
    println!("{game}, {}", plan.level().name);

    let mut first: Option<Vec<u8>> = None;
    for (n, step) in steps.iter().enumerate() {
        let words: Vec<_> = step.split(':').collect();
        let request = match words[..] {
            ["play", _, players] => {
                lobby.seat(players.parse().map_err(|_| "bad number of players")?)?;
                lobby.desk.front.menu().ok_or("no menu")?.focus = Zone::Play;
                lobby.press()?
            }
            ["continue", _, players] => {
                lobby.seat(players.parse().map_err(|_| "bad number of players")?)?;
                let focus = lobby.desk.front.menu().ok_or("no menu")?.focus;
                if focus != Zone::Continue {
                    return Err(format!("the cursor is on {focus:?} and not on Continue"));
                }
                let request = lobby.press()?;
                let from = request
                    .resume
                    .as_ref()
                    .ok_or("Continue starts from nothing")?;
                if std::fs::read(from).ok() != first {
                    return Err(format!(
                        "Continue goes on from another checkpoint: {from:?}"
                    ));
                }
                request
            }
            ["restart", _] => {
                let last = lobby.last.clone().ok_or("nothing to restart")?;
                lobby.desk.again(&last)
            }
            _ => return Err(format!("not understood: {step}")),
        };
        let before = saves(&private.join("Saved games"));
        lobby.play(request, words[1], &format!("match-{n}"))?;
        let there = saves(&private.join("Saved games"));
        if n == 0 {
            let [(_, bytes)] = &there[..] else {
                return Err(format!(
                    "{step} left {} checkpoints instead of one",
                    there.len()
                ));
            };
            first = Some(bytes.clone());
            // Before anybody presses anything else, "Continue" offers it, and nothing else.
            let desk = &lobby.desk;
            let offered = desk.front.room().chosen_checkpoint();
            let offered = offered.map(|p| desk.places.saved_game(&p.file()));
            if offered.and_then(|file| std::fs::read(file).ok()) != first {
                return Err(format!(
                    "{step}: Continue does not offer the first checkpoint"
                ));
            }
        }
        // By its bytes: the first one may have been moved to another name.
        let own = |(_, bytes): &(_, Vec<u8>)| !before.iter().any(|(_, old)| old == bytes);
        if n > 0 && words[0] == "play" && !there.iter().any(own) {
            return Err(format!("{step} saved no checkpoint of its own"));
        }
        let Some((place, bytes)) = there.iter().find(|(_, b)| Some(b) == first.as_ref()) else {
            return Err(format!(
                "{step}: THE FIRST CHECKPOINT IS LOST, {} others are there",
                there.len()
            ));
        };
        let place = place.strip_prefix(&private).unwrap_or(place).display();
        println!(
            "  {step}: the first checkpoint is there, {} bytes, {place}",
            bytes.len()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}
