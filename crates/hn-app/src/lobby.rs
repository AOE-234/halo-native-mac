//! What a double click opens: Halo Couch's lobby in a Mac window. It gets the graphics ready first, then starts every
//! match in a program of its own, this one again: an engine that does not end cleanly then costs nothing.
use crate::{
    games, live,
    options::{Folders, Options},
    play::RESTART,
};
use hn_abi::{HostError, HostResult};
use hn_input::{Input, Native, pairing::Bluetooth};
use hn_menu::{
    CollectionData, Desk, Device, Holder, LaunchRequest, Outcome, Places, Report, ScreenPage,
    ui::{Artwork, Window},
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationTerminateReply, NSEventModifierFlags, NSMenu, NSMenuItem,
};
use objc2_foundation::{NSObject, NSObjectProtocol, ns_string};
use std::{
    cell::Cell,
    fs::File,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The match prints this line when its own window is up.
pub const SHOWN: &str = "[app] the match has the screen";

fn failed(e: impl std::fmt::Display) -> HostError {
    HostError(e.to_string())
}

/// This program again, with its lines coming in one by one. They are kept in `log` too. It does not outlive this value.
struct Helper {
    child: Child,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
    /// Its exit code, once it has ended.
    code: Option<i32>,
}

/// A helper that is asked to end has this long. Then it is ended.
const LAST_WORDS: Duration = Duration::from_millis(1500);

impl Helper {
    fn start(command: &mut Command, log: &Path) -> HostResult<Self> {
        let named = |e: std::io::Error| HostError(format!("{}: {e}", log.display()));
        let mut kept = File::create(log).map_err(named)?;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(kept.try_clone().map_err(named)?);
        let mut child = command.spawn().map_err(failed)?;
        let out = child.stdout.take();
        let (sender, lines) = channel();
        let mut this = Self {
            child,
            lines,
            reader: None,
            code: None,
        };
        let out = out.ok_or_else(|| failed("no output"))?;
        this.reader = Some(std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                // Neither a full disk nor a closed lobby may stop a match.
                let _ = writeln!(kept, "{line}");
                let _ = sender.send(line);
            }
        }));
        Ok(this)
    }

    /// What it has said since the last call, and its exit code once it has ended. With the code come its very last lines.
    fn listen(&mut self) -> HostResult<(Vec<String>, Option<i32>)> {
        if self.code.is_none()
            && let Some(status) = self.child.try_wait().map_err(failed)?
        {
            self.code = Some(status.code().unwrap_or(1));
            // Its lines may still be on their way through the pipe. The reader ends behind the last one.
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
        Ok((self.lines.try_iter().collect(), self.code))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if self.code.is_some() || !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        // SAFETY: our own child, which has not been waited for, so the number is still its.
        unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
        let asked = Instant::now();
        while asked.elapsed() < LAST_WORDS {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn this_program(verb: &str, folders: &Folders) -> HostResult<Command> {
    let mut command = Command::new(std::env::current_exe().map_err(failed)?);
    command.arg(verb);
    folders.words(&mut command);
    Ok(command)
}

define_class!(
    // SAFETY: NSObject has no conditions for subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<Cell<bool>>]
    struct AppDelegate;
    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl NSApplicationDelegate for AppDelegate {
        // AppKit would end the program right here, and leave the helpers behind. The loop does it in order.
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            self.ivars().set(true);
            NSApplicationTerminateReply::TerminateCancel
        }
    }
);
impl AppDelegate {
    fn new(main: MainThreadMarker, quit: Rc<Cell<bool>>) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(quit);
        // SAFETY: NSObject's initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// "Quit Halo" with its key. Everything else is in the window.
fn menu_bar(app: &NSApplication, main: MainThreadMarker) {
    let (bar, holder, menu) = (NSMenu::new(main), NSMenuItem::new(main), NSMenu::new(main));
    // SAFETY: NSApplication's own action, sent to whoever has it.
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(main),
            ns_string!("Quit Halo"),
            Some(sel!(terminate:)),
            ns_string!("q"),
        )
    };
    quit.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
    menu.addItem(&quit);
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    app.setMainMenu(Some(&bar));
}

struct Match {
    helper: Helper,
    request: LaunchRequest,
    shown: bool,
}

fn start_match(options: &Options, epoch: usize, request: LaunchRequest) -> HostResult<Match> {
    let file = request.private.join("Match.json");
    let text = request.to_json().map_err(failed)?;
    std::fs::write(&file, text).map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    let mut command = this_program("play", &options.folders)?;
    command.arg("--request").arg(&file).arg("--window");
    if options.silent {
        command.arg("--mute");
    }
    if options.give_way {
        command.arg("--yield");
    }
    if let Some(script) = &options.pause_script {
        command
            .arg("--pause-script")
            .arg(script)
            .arg("--script-epoch")
            .arg(epoch.to_string());
    }
    if options.lobby_script.is_some() {
        println!(
            "[lobby] launch {} mode={} at {}",
            request.game,
            request.mode.unwrap_or(0),
            live::unix_ms()
        );
    }
    let log = if options.lobby_script.is_some() {
        request.private.join(format!("match-{epoch}.log"))
    } else {
        request.private.join("Last match.log")
    };
    let helper = Helper::start(&mut command, &log)?;
    Ok(Match {
        helper,
        request,
        shown: false,
    })
}

/// What a returning player waits for their controller at most.
const PATIENCE: Duration = Duration::from_secs(3);
/// How often the Mac's Bluetooth is asked for: that is a call into another process.
const BLUETOOTH: Duration = Duration::from_millis(500);

struct Lobby<'a> {
    options: &'a Options,
    app: Retained<NSApplication>,
    window: Window,
    input: Arc<Input>,
    /// Only one program can hold a controller on USB or a Switch 2 controller, so the lobby lets go for each match.
    native: Option<Native>,
    /// Test-only scripted controller input when `--lobby-script` is supplied.
    script: Option<live::PadScript>,
    script_ready: bool,
    epoch: usize,
    /// The controllers as they were when the match began, and who gets which when it is over.
    held: Vec<Device>,
    reseat: live::Reseat,
    preparing: Option<Helper>,
    playing: Option<Match>,
    began: Instant,
    bluetooth: (Instant, Bluetooth),
    /// How many controllers there are, for the page that shows how to connect one.
    known: usize,
}

/// Runs until the window is closed. `seconds`: closes by itself after that long, for checks.
pub fn run(options: &Options, seconds: Option<u64>) -> HostResult<()> {
    let folders = &options.folders;
    let script = options
        .lobby_script
        .as_deref()
        .map(|path| live::PadScript::load(path, false))
        .transpose()
        .map_err(failed)?;
    let main = MainThreadMarker::new().ok_or_else(|| failed("the lobby needs the main thread"))?;
    let places = Places::open(&folders.private, &folders.game).map_err(failed)?;
    let mut data = CollectionData::load(folders.menu.join("Content.json")).map_err(failed)?;
    // The games whose engines are in this program.
    let linked = |id: &str| games::by_id(id).is_ok_and(games::Game::is_linked);
    data.games.retain(|g| linked(&g.id));
    let art = Artwork::new(&folders.menu).map_err(failed)?;

    let app = NSApplication::sharedApplication(main);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    menu_bar(&app, main);
    let quit = Rc::new(Cell::new(false));
    let delegate = AppDelegate::new(main, quit.clone());
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.finishLaunching();
    let window = Window::new(Desk::new(data, places, live::display(), 0.), art, main);
    window.show();
    let input = Arc::new(Input::new());
    let began = Instant::now();
    let mut lobby = Lobby {
        options,
        app,
        window,
        native: script.is_none().then(|| listen(&input)),
        script,
        script_ready: false,
        epoch: 0,
        input,
        held: vec![],
        reseat: live::Reseat::new([], Duration::ZERO),
        preparing: None,
        playing: None,
        began,
        bluetooth: (began, Bluetooth::Unknown),
        known: 0,
    };
    lobby.get_ready();
    loop {
        let turn = Instant::now();
        // AppKit leaves something behind in every turn. This is not its own loop, so nobody else clears it away.
        let done = autoreleasepool(|_| lobby.turn())?;
        // Leaving here ends the helpers too.
        if done || quit.get() {
            return Ok(());
        }
        if seconds.is_some_and(|s| began.elapsed() > Duration::from_secs(s)) {
            let desk = lobby.window.desk.borrow();
            println!("lobby: ready {}, {} controllers", desk.ready(), lobby.known);
            return Ok(());
        }
        std::thread::sleep(lobby.pace().saturating_sub(turn.elapsed()));
    }
}

fn listen(input: &Arc<Input>) -> Native {
    let options = hn_input::Options {
        keyboard_player: None,
        background: false,
    };
    Native::start(input.clone(), options)
}

impl Lobby<'_> {
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }
    /// One turn for each picture of the screen. Behind a match there is only its end to wait for.
    fn pace(&self) -> Duration {
        if self.playing.as_ref().is_some_and(|m| m.shown) {
            return Duration::from_millis(30);
        }
        let hz = self.window.desk.borrow().screen.hz;
        Duration::from_secs_f64(1. / hz.clamp(60, 120) as f64)
    }
    fn get_ready(&mut self) {
        let log = self.options.folders.private.join("Getting ready.log");
        let helper = this_program("get-ready", &self.options.folders)
            .and_then(|mut command| Helper::start(&mut command, &log));
        match helper {
            Ok(helper) => self.preparing = Some(helper),
            // The page has a button to try again.
            Err(e) => {
                let mut desk = self.window.desk.borrow_mut();
                if let Err(e) = desk.line(&Report::Failed(e.0).to_line(), self.now()) {
                    eprintln!("menu: {e}");
                }
            }
        }
    }

    /// True when a player wants to quit.
    fn turn(&mut self) -> HostResult<bool> {
        let lines = self.prepared()?;
        self.played()?;
        if let Some(script) = &mut self.script {
            if !self.script_ready && self.window.desk.borrow().ready() {
                self.script_ready = true;
                script.begin(self.epoch, &self.input);
                println!("[lobby] ready at {}", live::unix_ms());
            }
            if self.playing.is_none() && self.script_ready {
                script.tick(&self.input);
            }
        }
        if let Some(native) = &self.native {
            self.reseat.tick(native, true);
        }
        let there = if self.script.is_some() {
            self.playing
                .is_none()
                .then(|| live::devices(None, &self.input))
        } else {
            self.native
                .as_ref()
                .filter(|_| self.reseat.is_done())
                .map(|n| live::devices(Some(n), &self.input))
        };
        // While a match has the controllers, and until they are back, nobody has left and nobody presses anything.
        let devices = there.as_ref().unwrap_or(&self.held);
        let mut outcomes = self.window.tick(devices, &lines, self.now());
        if let (Some(native), Some(_)) = (&self.native, &there) {
            if self.bluetooth.1 == Bluetooth::Unknown || self.bluetooth.0.elapsed() > BLUETOOTH {
                self.bluetooth = (Instant::now(), native.bluetooth());
            }
            let all = native.hub().devices();
            let more = all.len() > self.known;
            self.known = all.len();
            let mut desk = self.window.desk.borrow_mut();
            for (a, b) in desk.controllers(all, self.bluetooth.1) {
                native.hub().swap_players(a, b);
            }
            outcomes.extend(desk.take_outcomes());
            // Whoever connects a controller in the Mac's own settings has those in front. It counts there too, and brings
            // the lobby back.
            let connecting = desk.ready() && desk.front.room().page == ScreenPage::Connect;
            drop(desk);
            native.set_background(connecting);
            if connecting && more && !native.is_in_front() {
                self.window.show();
            }
        }
        for outcome in outcomes {
            if self.carry_out(outcome) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The lines of the process that prepares the graphics.
    fn prepared(&mut self) -> HostResult<Vec<String>> {
        let Some(helper) = &mut self.preparing else {
            return Ok(vec![]);
        };
        let (mut lines, ended) = helper.listen()?;
        lines.retain(|l| l.starts_with(['{', '"']));
        if let Some(code) = ended {
            if code != 0 && !lines.iter().any(|l| l.contains("failed")) {
                let words = format!("The preparing step ended with {code}.");
                lines.push(Report::Failed(words).to_line());
            }
            self.preparing = None;
        }
        Ok(lines)
    }

    /// Looks after the match that runs.
    fn played(&mut self) -> HostResult<()> {
        let Some(game) = &mut self.playing else {
            return Ok(());
        };
        let (lines, ended) = game.helper.listen()?;
        if !game.shown && lines.iter().any(|l| l == SHOWN) {
            game.shown = true;
            self.window.hide();
            self.app
                .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        }
        let Some(code) = ended else { return Ok(()) };
        let request = game.request.clone();
        self.playing = None;
        if code == RESTART {
            let request = self.window.desk.borrow_mut().again(&request);
            self.start(request);
            // The loading page, not the Mac's desktop, until the match's window is there again.
            self.to_front();
        } else {
            let now = self.now();
            let seats = self.window.desk.borrow_mut().returned(code, now);
            self.back(seats);
        }
        Ok(())
    }
    /// The lobby has the screen and the controllers again.
    fn back(&mut self, left: Vec<Holder>) {
        if let Some(script) = &mut self.script {
            self.epoch += 1;
            script.begin(self.epoch, &self.input);
            println!("[lobby] ready at {}", live::unix_ms());
            self.to_front();
            return;
        }
        let held = |d: &Device| Holder {
            name: d.name.clone(),
            twin: d.twin,
            ids: d.ids.clone(),
        };
        let seats: Vec<_> = {
            let desk = self.window.desk.borrow();
            let seats = &desk.front.room().party.seats;
            seats
                .iter()
                .map(|s| (s.device.place, held(&s.device)))
                .collect()
        };
        // What the match said is newer than what the lobby remembers.
        let named = |(i, (place, old)): (usize, (usize, Holder))| {
            (place, left.get(i).cloned().unwrap_or(old))
        };
        let wanted: Vec<_> = seats.into_iter().enumerate().map(named).collect();
        self.reseat = live::Reseat::new(wanted, PATIENCE);
        self.native = Some(listen(&self.input));
        self.to_front();
    }
    fn to_front(&self) {
        self.app
            .setActivationPolicy(NSApplicationActivationPolicy::Regular);
        self.window.show();
    }

    /// Hands over to a match. When it cannot start, the lobby says why and stays.
    fn start(&mut self, request: LaunchRequest) {
        if self.native.is_some() || self.script.is_some() {
            self.held = live::devices(self.native.as_ref(), &self.input);
            self.held
                .iter_mut()
                .for_each(|d| d.pad = Default::default());
            self.native = None;
        }
        match start_match(self.options, self.epoch, request) {
            Ok(game) => {
                self.playing = Some(game);
                let mut desk = self.window.desk.borrow_mut();
                if let Some(room) = desk.front.menu() {
                    (room.in_game, room.show_menu) = (true, false);
                    room.busy_text = "Loading…".into();
                }
            }
            Err(e) => {
                let now = self.now();
                self.window.desk.borrow_mut().not_started(&e.0, now);
                self.back(vec![]);
            }
        }
    }

    /// True for quitting.
    fn carry_out(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Launch(mut request) => {
                // Whoever switched the TV on, or changed its picture, meanwhile gets that one.
                let screen = live::display();
                let mut desk = self.window.desk.borrow_mut();
                if screen != desk.screen {
                    desk.screen = screen;
                    desk.fit(&mut request);
                }
                drop(desk);
                self.start(*request);
            }
            Outcome::Controllers(effect) => {
                if let Some(native) = &self.native {
                    native.carry_out(effect);
                }
            }
            Outcome::Reorder(on) => {
                let hub = self.native.as_ref().map(Native::hub);
                match hub {
                    Some(hub) if on => hub.begin_reorder(),
                    Some(hub) => hub.end_reorder(),
                    None => {}
                }
            }
            Outcome::TryAgain => self.get_ready(),
            Outcome::Quit => return true,
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn log(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hn-lobby-{name}-{}.log", std::process::id()))
    }
    fn shell(words: &str, log: &Path) -> Helper {
        Helper::start(Command::new("/bin/sh").args(["-c", words]), log).unwrap()
    }

    #[test]
    fn the_last_line_of_a_helper_is_never_lost() {
        let file = log("last");
        for _ in 0..40 {
            // It ends in the same moment as it speaks, after more than one pipe can hold.
            let many = "i=0; while [ $i -lt 2000 ]; do echo a line that takes some room $i; i=$((i+1)); done";
            let mut helper = shell(&format!("{many}; echo ready; exit 3"), &file);
            let mut lines = vec![];
            let code = loop {
                let (more, code) = helper.listen().unwrap();
                lines.extend(more);
                if let Some(code) = code {
                    break code;
                }
            };
            assert_eq!((code, lines.len()), (3, 2001));
            assert_eq!(lines.last().unwrap(), "ready");
            assert_eq!(helper.listen().unwrap(), (vec![], Some(3)));
        }
        let kept = std::fs::read_to_string(&file).unwrap();
        assert!(kept.ends_with("ready\n"));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_helper_ends_with_the_lobby() {
        let file = log("drop");
        // SAFETY: signal 0 only asks whether there is such a process.
        let lives = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        for words in ["exec sleep 60", "trap '' TERM; while :; do sleep 0.1; done"] {
            let helper = shell(words, &file);
            let pid = helper.child.id();
            std::thread::sleep(Duration::from_millis(200));
            assert!(lives(pid));
            let began = Instant::now();
            drop(helper);
            assert!(!lives(pid), "{words}");
            assert!(began.elapsed() < LAST_WORDS + Duration::from_secs(1));
        }
        std::fs::remove_file(file).unwrap();
    }
}
