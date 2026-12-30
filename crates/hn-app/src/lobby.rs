//! What a double click opens: Halo Couch's lobby in a Mac window. It gets the graphics ready first, then starts every
//! match in a program of its own, this one again: an engine that does not end cleanly then costs nothing.
use crate::{
    ahead::{Ahead, VOID},
    awake::Awake,
    bar::{Quit, menu_bar},
    behind::{Covered, Hands, Place},
    forward::{self, Forward},
    games, helpers, left_out, live, only, onscreen,
    options::{Folders, Options},
    others::{self, AfterQuestion, OtherGame, Others, Who},
    pipelines,
    play::{AGAIN, HANDED_OVER, LEAVING, RESTART},
};
use block2::RcBlock;
use hn_abi::{HostError, HostResult};
use hn_input::{Input, Native, pairing::Bluetooth};
use hn_menu::{
    CollectionData, Desk, Device, ENGINES, Fits, Holder, LaunchRequest, Outcome, Output, Places,
    Report, new_file, refusal,
    ui::{Artwork, Window, refresh::Pacer},
};
use hn_present::Mode;
use objc2::{
    MainThreadMarker,
    rc::{Retained, autoreleasepool},
};
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy};
use objc2_core_graphics::{CGDisplayIsAsleep, CGMainDisplayID};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer, ns_string};
use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::NonNull,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

mod turns;

/// The match prints this line when its own window is up.
pub const SHOWN: &str = "[app] the match has the screen";

fn failed(e: impl std::fmt::Display) -> HostError {
    HostError(e.to_string())
}

/// This program again, with its lines coming in one by one. They are kept in `log` too. Neither it nor what it starts
/// itself outlives this value: they are a process group of their own.
pub struct Helper {
    child: Child,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
    /// Its exit code, once it has ended.
    code: Option<i32>,
}

/// A helper that is asked to end has this long. Then it is ended. A match saves its last checkpoint in that time:
/// [`crate::last_words`].
pub const LAST_WORDS: Duration = Duration::from_millis(1500);

impl Helper {
    fn start(command: &mut Command, log: &Path) -> HostResult<Self> {
        Self::start_with(command, log, Stdio::null())
    }
    /// One that hears what [`Self::tell`] says, and that a word from macOS to end at once ends at once: it has nothing to
    /// save.
    pub fn start_ahead(command: &mut Command, log: &Path) -> HostResult<Self> {
        let this = Self::start_with(command, log, Stdio::piped())?;
        AHEAD.set(Some(this.child.id() as libc::pid_t));
        Ok(this)
    }
    fn start_with(command: &mut Command, log: &Path, input: Stdio) -> HostResult<Self> {
        let named = |e: std::io::Error| HostError(format!("{}: {e}", log.display()));
        let mut kept = new_file(log).map_err(named)?;
        command
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(kept.try_clone().map_err(named)?)
            .process_group(0);
        let mut child = command.spawn().map_err(failed)?;
        HELPERS.with_borrow_mut(|all| all.push(child.id() as libc::pid_t));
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

    pub fn id(&self) -> u32 {
        self.child.id()
    }
    /// Until it has ended, which somebody has seen to.
    pub fn wait(mut self) {
        if self.code.is_none() {
            self.code = self
                .child
                .wait()
                .ok()
                .map(|status| status.code().unwrap_or(1));
        }
    }
    /// One line, the only one. From here on it is a match like any other.
    pub fn tell(&mut self, line: &str) -> std::io::Result<()> {
        AHEAD.set(None);
        let mut input = self
            .child
            .stdin
            .take()
            .ok_or(std::io::ErrorKind::BrokenPipe)?;
        writeln!(input, "{line}")
    }
    /// What it has said since the last call, and its exit code once it has ended. With the code come its very last lines.
    pub fn listen(&mut self) -> HostResult<(Vec<String>, Option<i32>)> {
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

thread_local! {
    /// The helpers that are there, all of them started by the main thread. For [`end_all`], which cannot ask the lobby.
    static HELPERS: RefCell<Vec<libc::pid_t>> = const { RefCell::new(vec![]) };
    /// The one of them that is loaded ahead. It may be stopped, and then hears no other signal than the last.
    static AHEAD: Cell<Option<libc::pid_t>> = const { Cell::new(None) };
}
/// Sends `signal` to a helper and to all that it started. False: nobody is there any more.
fn tell_group(helper: libc::pid_t, signal: libc::c_int) -> bool {
    // SAFETY: its own process group, which keeps its number for as long as somebody is in it.
    unsafe { libc::kill(-helper, signal) == 0 }
}
/// Asks them to end, then ends them. `is_over` waits for the helper itself.
fn end_groups(helpers: &[libc::pid_t], mut is_over: impl FnMut(libc::pid_t) -> bool) {
    let mut left = helpers.to_vec();
    for &helper in &left {
        tell_group(helper, libc::SIGTERM);
    }
    let asked = Instant::now();
    while !left.is_empty() && asked.elapsed() < LAST_WORDS {
        left.retain(|&helper| !is_over(helper) || tell_group(helper, 0));
        std::thread::sleep(Duration::from_millis(10));
    }
    for helper in left {
        tell_group(helper, libc::SIGKILL);
    }
}
/// Ends every helper from outside the lobby's loop. Only for the end of the program: nobody can ask for their exit codes
/// afterwards.
fn end_all() {
    if let Some(ahead) = AHEAD.take() {
        tell_group(ahead, libc::SIGKILL);
    }
    end_groups(&HELPERS.take(), |helper| {
        // SAFETY: our own child. 0: it is still there.
        unsafe { libc::waitpid(helper, std::ptr::null_mut(), libc::WNOHANG) != 0 }
    });
}

/// Ends a match that was loaded ahead, which has nothing to save. Gives it back for [`Helper::wait`], on any thread.
pub fn end_at_once(helper: Helper) -> Helper {
    let id = helper.id() as libc::pid_t;
    HELPERS.with_borrow_mut(|all| all.retain(|&helper| helper != id));
    AHEAD.set(None);
    if helper.code.is_none() {
        tell_group(id, libc::SIGKILL);
    }
    helper
}

impl Drop for Helper {
    fn drop(&mut self) {
        let id = self.child.id() as libc::pid_t;
        HELPERS.with_borrow_mut(|all| all.retain(|&helper| helper != id));
        if self.code.is_some() || !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let child = &mut self.child;
        end_groups(&[child.id() as libc::pid_t], |_| {
            !matches!(child.try_wait(), Ok(None))
        });
        let _ = self.child.wait();
    }
}

/// Why there is no menu, for whoever opened the app. `game`: where the games should be.
pub fn excuse(game: &Path, why: &str) -> String {
    // It says what to do. Neither another try nor a fresh copy helps then.
    if why == only::NO_ANSWER {
        return why.into();
    }
    if !game.as_os_str().is_empty() && !game.is_dir() {
        return format!(
            "The games are not where they were:\n{}\n\nIf the folder was moved or renamed, put it back. If it is on another drive, connect the drive. Then open Halo again.",
            game.display()
        );
    }
    format!(
        "What went wrong:\n{why}\n\nTry opening Halo again. If it still won’t open, replace it with a fresh copy of the app."
    )
}
/// One plain window with these words. Comes back when it is closed, by the mouse, the keyboard or any controller.
pub fn say(words: &str) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    let alert = NSAlert::new(main);
    alert.setMessageText(ns_string!("Halo can’t open"));
    let words = format!("{words}\n\nPress any button on a controller, or click OK.");
    alert.setInformativeText(&NSString::from_str(&words));
    let native = listen(&Arc::new(Input::new()));
    let pressed = Cell::new(None::<u32>);
    let look = RcBlock::new(move |_: NonNull<NSTimer>| {
        let now = native.hub().devices().iter().map(|d| d.presses).sum();
        // One that comes with a button down has not answered yet.
        if pressed
            .replace(Some(now))
            .is_some_and(|before| now > before)
        {
            NSApplication::sharedApplication(main).abortModal();
        }
    });
    // SAFETY: the block is only called on this thread's run loop. The timer is ended below.
    let timer = unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &look);
        NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        timer
    };
    alert.runModal();
    timer.invalidate();
}

fn this_program(verb: &str, folders: &Folders) -> HostResult<Command> {
    let mut command = Command::new(std::env::current_exe().map_err(failed)?);
    command.arg(verb);
    folders.words(&mut command);
    Ok(command)
}

/// The program that gets the graphics ready, for the only lobby there is.
fn prepare(folders: &Folders) -> HostResult<Helper> {
    let mut command = this_program("get-ready", folders)?;
    let log = folders.private.join("Getting ready.log");
    Helper::start(helpers::mine(&mut command), &log)
}

struct Match {
    helper: Helper,
    request: LaunchRequest,
    shown: bool,
    /// It may take the front.
    agreed: bool,
    /// It was loaded before somebody pressed Play.
    ahead: bool,
    /// Its players start it again, and the lobby's loading page is there already.
    again: bool,
    /// All it says, its reason for stopping too.
    log: PathBuf,
}

/// The match that was left finishes behind the lobby: its last checkpoint, its film, its Forge map. There is one at most,
/// and no other match runs beside it.
struct Behind<N> {
    ending: Option<Ending>,
    /// What the players want to play as soon as it is over.
    next: Option<N>,
}
struct Ending {
    helper: Helper,
    game: String,
    log: PathBuf,
    since: Instant,
}
/// It is over.
struct Over<N> {
    game: String,
    log: PathBuf,
    /// Its exit code. `None`: it did not end, and was ended.
    code: Option<i32>,
    next: Option<N>,
}
impl<N> Behind<N> {
    fn is_busy(&self) -> bool {
        self.ending.is_some()
    }
    /// Gives `next` back if it may start at once. Otherwise it is kept for later.
    fn ask(&mut self, next: N) -> Option<N> {
        if !self.is_busy() {
            return Some(next);
        }
        self.next = Some(next);
        None
    }
    /// Is it over? After `limit` it is ended.
    fn look(&mut self, limit: Duration) -> HostResult<Option<Over<N>>> {
        let Some(ending) = &mut self.ending else {
            return Ok(None);
        };
        let (_, code) = ending.helper.listen()?;
        if code.is_none() && ending.since.elapsed() < limit {
            return Ok(None);
        }
        let next = self.next.take();
        // Without a code, dropping the helper ends it.
        Ok(self.ending.take().map(|ending| Over {
            game: ending.game,
            log: ending.log,
            code,
            next,
        }))
    }
}
/// The players start a match again. What the lobby does with what the old one has just said.
#[derive(Debug, PartialEq, Eq)]
enum Again {
    /// Its engine has ended. The loading page may lie over it.
    Page,
    /// Its program has ended. **Not before that:** Halo 3, ODST, Reach and Halo 4 hand over a mission's last checkpoint two
    /// seconds after they were told to end, and the new match moves aside what lies in that place.
    Start,
}
fn again(lines: &[String], ended: Option<i32>) -> Option<Again> {
    match ended {
        Some(RESTART) => Some(Again::Start),
        None if lines.iter().any(|l| l == AGAIN) => Some(Again::Page),
        _ => None,
    }
}

/// A match gives up by itself after [`LEAVING`], and says why. This is for one that cannot even do that.
const PATIENCE_BEHIND: Duration = LEAVING.saturating_add(Duration::from_secs(2));
/// What the players hear of an end that was none.
fn trouble(code: Option<i32>) -> Option<&'static str> {
    match code {
        Some(0) => None,
        Some(_) => Some("The last match did not end well. What was saved before is still there."),
        None => Some(
            "The last match wouldn’t close, so Halo stopped it. What was saved before is still there.",
        ),
    }
}

/// Why a program of ours stopped, from what `main` writes at its end.
fn reason(log: &Path) -> Option<String> {
    let text = std::fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut lines = text.lines().rev();
    lines.find_map(|l| l.strip_prefix("stopped: ").map(str::to_owned))
}

/// What the lobby has to say about a match that is over.
#[derive(Debug, PartialEq)]
enum MatchEnd {
    /// The game does not play this rule there, and ended the match by itself. The window may have been seen by then.
    Refused,
    /// Nobody saw it, so without the reason the lobby could only say that it stopped.
    NotStarted(String),
    Left,
}
impl MatchEnd {
    fn of(shown: bool, code: i32, log: &Path) -> Self {
        match (code != 0).then(|| reason(log)).flatten() {
            Some(why) if refusal(&why) => Self::Refused,
            Some(why) if !shown => Self::NotStarted(why),
            _ => Self::Left,
        }
    }
}

/// Does the lobby start this match once more, in the ordinary way? One that was loaded ahead may stop for a reason that an
/// ordinary start does not have.
fn falls_back(ahead: bool, shown: bool, code: i32, end: &MatchEnd) -> bool {
    ahead && !shown && code != 0 && *end != MatchEnd::Refused
}

const LAST_LOG: &str = "Last match.log";
/// So many matches that stopped are remembered.
const STOPPED: usize = 10;

/// Keeps what a match said that stopped: a missing pipeline, for example, is named nowhere else.
pub fn keep_log(log: &Path, game: &str) {
    let folder = log.with_file_name("Stopped matches");
    // What is cleared away below would be somebody else's.
    if folder.is_symlink() {
        eprintln!("{}: a link, so nothing is kept there", folder.display());
        return;
    }
    let when = live::unix_ms();
    let copied = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::copy(log, folder.join(format!("{when} {game}.log"))));
    if let Err(e) = copied {
        eprintln!("{}: {e}", folder.display());
        return;
    }
    // Only our own, the oldest first: ordinary files with exactly the name from above.
    let mut all: Vec<_> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let item = item.ok()?;
            let name = item.file_name().into_string().ok()?;
            let (when, game) = name.strip_suffix(".log")?.split_once(' ')?;
            let ours = when.len() == 13
                && when.bytes().all(|b| b.is_ascii_digit())
                && ENGINES.contains(&game)
                && item.file_type().ok()?.is_file();
            ours.then(|| (name.clone(), item.path()))
        })
        .collect();
    all.sort();
    let many = all.len().saturating_sub(STOPPED);
    for (_, path) in all.drain(..many) {
        let _ = std::fs::remove_file(path);
    }
}

/// This program again, for a match that `file` describes.
pub fn match_command(options: &Options, epoch: usize, file: &Path) -> HostResult<Command> {
    let mut command = this_program("play", &options.folders)?;
    command.arg("--request").arg(file).arg("--window");
    if options.strict {
        command.arg("--strict");
    }
    if options.silent {
        command.arg("--mute");
    }
    if options.give_way {
        command.arg("--yield");
    }
    if options.screen_mode != Mode::default() {
        command.args(["--screen-mode", options.screen_mode.name()]);
    }
    if options.log.is_some() {
        let pictures = options
            .folders
            .private
            .join(format!("pictures-{epoch}.csv"));
        command.arg("--log").arg(pictures);
    }
    if let Some((epoch, step)) = options.over_at {
        command.args(["--over-at", &format!("{epoch}:{step}")]);
    }
    if let Some(script) = &options.pause_script {
        command
            .arg("--pause-script")
            .arg(script)
            .arg("--script-epoch")
            .arg(epoch.to_string());
    }
    Ok(command)
}

fn start_match(
    options: &Options,
    epoch: usize,
    request: LaunchRequest,
    ahead: &mut Ahead,
) -> HostResult<Match> {
    let file = request.private.join("Match.json");
    let text = request.to_json().map_err(failed)?;
    new_file(&file)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    let mut command = match_command(options, epoch, &file)?;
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
        request.private.join(LAST_LOG)
    };
    // The log of a match that the lobby did not see the end of.
    left_out::collect(&log, &request.private);
    let there = ahead.play(&request, &log);
    let is_ahead = there.is_some();
    let helper = match there {
        Some(helper) => helper,
        None => Helper::start(helpers::mine(&mut command), &log)?,
    };
    Ok(Match {
        helper,
        request,
        shown: false,
        agreed: false,
        ahead: is_ahead,
        again: false,
        log,
    })
}

/// What a returning player waits for their controller at most.
const PATIENCE: Duration = Duration::from_secs(3);
/// How often the Mac's Bluetooth is asked for: that is a call into another process.
const BLUETOOTH: Duration = Duration::from_millis(500);
const SOUND: Duration = Duration::from_secs(1);
/// How often the lobby looks whether a match should be loaded ahead.
const AHEAD_LOOKS: Duration = Duration::from_millis(100);

/// The name of the sound device, asked for beside the page: macOS's sound service can hang, and the page must not.
#[derive(Default)]
struct Heard {
    asked: Option<Instant>,
    answer: Option<Receiver<String>>,
}
impl Heard {
    /// Every turn. Gives the name when there is an answer, and asks again a while later. Never a second time beside the
    /// first.
    fn look(&mut self, ask: impl FnOnce() -> String + Send + 'static) -> Option<String> {
        if let Some(answer) = &self.answer {
            let name = match answer.try_recv() {
                Err(TryRecvError::Empty) => return None,
                name => name.ok(),
            };
            self.answer = None;
            return name;
        }
        if self.asked.is_none_or(|at| at.elapsed() > SOUND) {
            self.asked = Some(Instant::now());
            let (sender, answer) = channel();
            self.answer = Some(answer);
            std::thread::spawn(move || {
                // Nobody may be there any more to hear it.
                let _ = sender.send(ask());
            });
        }
        None
    }
}

/// How evenly the lobby runs, for the checks: the times from one turn to the next since the last line about it.
#[derive(Default)]
struct Even {
    last: Option<Instant>,
    turns: usize,
    late: usize,
    longest: Duration,
}
impl Even {
    /// Two pictures of a screen with 120 a second.
    const LATE: Duration = Duration::from_micros(16_667);

    fn turn(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            let gap = now - last;
            self.turns += 1;
            self.late += usize::from(gap > Self::LATE);
            self.longest = self.longest.max(gap);
        }
    }
    fn say(&mut self) {
        let Self {
            turns,
            late,
            longest,
            ..
        } = std::mem::take(self);
        let longest = longest.as_secs_f64() * 1e3;
        println!("[lobby] {turns} turns, {late} later than 16.7 ms, the longest {longest:.1} ms");
    }
}

struct Lobby<'a> {
    options: &'a Options,
    app: Retained<NSApplication>,
    window: Window,
    input: Arc<Input>,
    motor: [bool; 4],
    /// Only one program can hold a controller on USB or a Switch 2 controller, so the lobby lets go for each match.
    native: Option<Native>,
    /// Test-only scripted controller input when `--lobby-script` is supplied.
    script: Option<live::PadScript>,
    script_ready: bool,
    even: Even,
    /// For checks: it was laid on top, and is not in front yet.
    comes: Cell<bool>,
    epoch: usize,
    /// The controllers as they were when the match began, and who gets which when it is over.
    held: Vec<Device>,
    reseat: live::Reseat,
    refusals: Refusals,
    preparing: Option<Helper>,
    playing: Option<Match>,
    behind: Behind<LaunchRequest>,
    /// What the players will probably play next, loaded while they still choose.
    ahead: Ahead,
    ahead_looked: Instant,
    /// Something was left out of the pictures since the players left the lobby.
    left_out: bool,
    began: Instant,
    bluetooth: (Instant, Bluetooth),
    heard: Heard,
    /// How many controllers there are, for the page that shows how to connect one.
    known: usize,
    covered: Covered,
    /// What is in front of the lobby, or of its match.
    front: Who,
    /// The same while a match runs, for its end.
    other_game: OtherGame,
    hands: Hands,
    others: Others,
    question: AfterQuestion,
    forward: Forward,
    /// The screen is off.
    dark: bool,
    awake: Awake,
    /// The last one here: the helpers above have ended when the next lobby may open.
    only: only::Only,
}

/// The games whose engines are in this program.
fn game_list(folders: &Folders) -> HostResult<CollectionData> {
    let mut data = CollectionData::load(folders.menu.join("Content.json")).map_err(failed)?;
    let linked = |id: &str| games::by_id(id).is_ok_and(games::Game::is_linked);
    data.games.retain(|g| linked(&g.id));
    Ok(data)
}
/// What the games refuse is in some 1,600 small files. They are read beside the page, which never waits for the disk:
/// until they are read the menu offers everything.
struct Refusals {
    reader: Receiver<Fits>,
    /// Read, and not in the menu yet.
    read: Option<Arc<Fits>>,
    began: Instant,
    /// What the helper said meanwhile.
    lines: Vec<String>,
}
/// So long the menu opens later for them, so that its lists rarely change while somebody looks.
const REFUSALS: Duration = Duration::from_secs(1);
impl Refusals {
    fn begin(data: &CollectionData, game: PathBuf, private: PathBuf) -> Self {
        let there: Vec<_> = data.games.iter().map(|g| g.id.clone()).collect();
        let (sender, reader) = channel();
        std::thread::spawn(move || {
            // Nobody may be there any more to hear it.
            let _ = sender.send(Fits::read(
                &game,
                &private,
                there.iter().map(String::as_str),
            ));
        });
        Self {
            reader,
            read: None,
            began: Instant::now(),
            lines: vec![],
        }
    }
    /// Every turn, with what the helper says. Gives what the menu may hear of it now.
    fn turn(&mut self, desk: &mut Desk, lines: Vec<String>) -> Vec<String> {
        self.lines.extend(lines);
        let over = match self.reader.try_recv() {
            Ok(fits) => {
                self.read = Some(Arc::new(fits));
                true
            }
            Err(TryRecvError::Disconnected) => true,
            Err(TryRecvError::Empty) => false,
        };
        self.read.take_if(|fits| desk.know(fits));
        if over || self.began.elapsed() >= REFUSALS {
            std::mem::take(&mut self.lines)
        } else {
            vec![]
        }
    }
}
/// Everything that the menu offers, for the checks.
pub fn offers(options: &Options) -> HostResult<()> {
    let folders = &options.folders;
    let mut data = game_list(folders)?;
    let fits = Refusals::begin(&data, folders.game.clone(), folders.private.clone());
    data.fits = fits.reader.recv().ok().map(Arc::new);
    let all = serde_json::to_string(&hn_menu::offers(&Arc::new(data)));
    println!("{}", all.map_err(|e| failed(e.to_string()))?);
    Ok(())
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
    // Before anything of this one can be seen, heard or written.
    let Some(only) = only::first(places.private(), only::PATIENCE, forward::hand_to)? else {
        return Ok(());
    };
    // It needs nothing of the window, and what it says waits until somebody listens.
    let mut log = options
        .log_turns
        .as_deref()
        .map(turns::Log::open)
        .transpose()
        .map_err(failed)?;
    let preparing = prepare(folders);
    let data = game_list(folders)?;
    let refusals = Refusals::begin(&data, folders.game.clone(), places.private().to_owned());
    // The outer pool lives until exit. Drain temporary AppKit objects
    // created by the window, menus and initial display before the loop.
    let (app, quit, screen, window) = autoreleasepool(|_| -> HostResult<_> {
        let art = Artwork::new(&folders.menu).map_err(failed)?;

        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        menu_bar(&app, main);
        // At once is only when the Mac is shut down. Otherwise `leaves` saves first.
        let quit = Quit::listen(end_all)?;
        app.finishLaunching();
        // Only now. Later the window stays where it is put.
        let (screen, _) = hn_present::screens::first(main);
        let desk = Desk::new(data, places, live::display(screen), 0.);
        let window = Window::new(desk, art, screen, main);
        if !options.silent {
            let speakers = onscreen::wants_speakers(&window);
            hn_audio::device::begin(screen.and_then(onscreen::monitor), speakers);
        }
        window.show();
        Ok((app, quit, screen, window))
    })?;
    let input = Arc::new(Input::new());
    let began = Instant::now();
    let mut lobby = Lobby {
        options,
        app,
        window,
        native: script.is_none().then(|| listen(&input)),
        script,
        script_ready: false,
        motor: [false; 4],
        even: Even::default(),
        comes: Cell::new(false),
        epoch: 0,
        input,
        held: vec![],
        reseat: live::Reseat::new([], Duration::ZERO),
        refusals,
        preparing: None,
        playing: None,
        behind: Behind {
            ending: None,
            next: None,
        },
        ahead: Ahead::new(&folders.private),
        ahead_looked: began,
        left_out: false,
        began,
        bluetooth: (began, Bluetooth::Unknown),
        heard: Heard::default(),
        known: 0,
        covered: Covered::default(),
        front: Who::Us,
        other_game: OtherGame::default(),
        hands: Hands::default(),
        others: Others::default(),
        question: AfterQuestion::default(),
        forward: Forward::default(),
        dark: false,
        awake: Awake::default(),
        only,
    };
    if seconds.is_some() || lobby.script.is_some() {
        lobby.window.desk.borrow_mut().never_ask();
    } else {
        lobby
            .window
            .desk
            .borrow_mut()
            .listen_with(hn_voice::Voice::new());
    }
    lobby.prepares(preparing);
    let mut place = onscreen::Place::new(screen);
    let mut pacer = Pacer::interactive(main);
    let mut tick = None;
    loop {
        let turn = Pacer::now();
        // AppKit leaves something behind in every turn. This is not its own loop, so nobody else clears it away.
        let done = autoreleasepool(|_| lobby.turn())?;
        autoreleasepool(|_| place.look(&lobby.window, lobby.playing.is_some()));
        // Leaving here ends the helpers too.
        if quit.takes_next_screen() && lobby.playing.is_none() {
            lobby.window.go_on();
        }
        if let Some(log) = &mut log {
            let submitted = lobby.window.flush_submission();
            let page = turns::page(&lobby.window.desk.borrow());
            log.record(page, turn, Pacer::now(), tick, submitted);
        }
        if leaves(done, &quit, &lobby.window.desk) {
            if lobby.finish_unseen(&quit)? {
                tick = None;
                continue;
            }
            return Ok(());
        }
        if seconds.is_some_and(|s| began.elapsed() > Duration::from_secs(s)) {
            let desk = lobby.window.desk.borrow();
            println!("lobby: ready {}, {} controllers", desk.ready(), lobby.known);
            drop(desk);
            lobby.finish_unseen(&quit)?;
            return Ok(());
        }
        autoreleasepool(|_| {
            let interval = lobby.pace();
            let screen = if lobby.dark || interval == Duration::from_millis(30) {
                None
            } else {
                lobby.window.refresh_screen()
            };
            tick = pacer.wait(screen.as_deref(), main, turn, interval.as_secs_f64());
        });
    }
}

fn listen(input: &Arc<Input>) -> Native {
    let options = hn_input::Options {
        keyboard_player: None,
        background: false,
    };
    Native::start(input.clone(), options)
}

/// Whether the lobby ends now. `done`: a player chose that on the page, which has saved by then. Command-Q, the menu bar
/// and the Dock come past the page.
fn leaves(done: bool, quit: &Quit, desk: &RefCell<Desk>) -> bool {
    if !done && quit.is_asked() {
        let mut desk = desk.borrow_mut();
        desk.quit();
        desk.take_outcomes();
    }
    done || quit.is_asked()
}

/// The lobby after a match.
fn comes_back(other: &OtherGame, show: impl FnOnce(), show_behind: impl FnOnce()) {
    match other.is_there() {
        true => show_behind(),
        false => show(),
    }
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
        // The one that failed is gone before the next one starts.
        self.preparing = None;
        self.prepares(prepare(&self.options.folders));
    }
    fn prepares(&mut self, helper: HostResult<Helper>) {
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
        let lines = (self.refusals).turn(&mut self.window.desk.borrow_mut(), lines);
        self.played()?;
        self.look_behind()?;
        self.look_at_the_door();
        if self.playing.is_none()
            && !self.options.silent
            && let Some(name) = self.heard.look(hn_audio::device::name)
        {
            self.window.desk.borrow_mut().hear(name);
        }
        if self.comes.get() && self.app.isActive() {
            self.comes.set(false);
            println!("[lobby] in front at {}", live::unix_ms());
        }
        if let Some(script) = &mut self.script {
            if !self.script_ready && self.window.desk.borrow().ready() {
                self.script_ready = true;
                script.begin(self.epoch, &self.input);
                println!("[lobby] ready at {}", live::unix_ms());
            }
            if self.playing.is_none() && self.script_ready {
                self.even.turn(Instant::now());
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
        let (who, place) = self.look_in_front(there.as_deref());
        let there = there.map(|there| {
            let mut desk = self.window.desk.borrow_mut();
            self.hands.look(&mut desk, who, place, self.dark, &there)
        });
        if there.is_none() {
            // These neutral copies keep seats intact while the readers restart.
            self.window.desk.borrow_mut().set_in_front(false);
        }
        let devices = there.as_ref().unwrap_or(&self.held);
        if self.native.is_some() {
            self.awake.look(devices, self.preparing.is_some());
        }
        let mut outcomes = self.window.tick(devices, &lines, self.now());
        if let Some(native) = &self.native {
            let desk = self.window.desk.borrow();
            native.set_awaited(self.reseat.is_awaiting(&desk.front.room().party));
        }
        if let (Some(native), Some(_)) = (&self.native, &there) {
            if self.bluetooth.1 == Bluetooth::Unknown || self.bluetooth.0.elapsed() > BLUETOOTH {
                self.bluetooth = (Instant::now(), native.bluetooth());
                self.dark = CGDisplayIsAsleep(self.window.display().unwrap_or(CGMainDisplayID()));
            }
            let all = native.hub().devices();
            self.known = all.len();
            let mut desk = self.window.desk.borrow_mut();
            // Workspace can name us before the reader receives its focus notification.
            // The display and the match may also have changed since Hands::look.
            if !native.is_in_front() || self.dark || self.playing.is_some() {
                desk.set_in_front(false);
            }
            let joined = !desk.front.room().party.seats.is_empty();
            if let Some(wanted) = desk.front.room().discovery() {
                desk.air(native.air(joined, wanted));
            } else {
                desk.air(Default::default());
            }
            for (a, b) in desk.controllers(all, self.bluetooth.1) {
                native.hub().swap_players(a, b);
            }
            outcomes.extend(desk.take_outcomes());
            drop(desk);
            native.set_background(matches!(
                place,
                Place::Behind | Place::Called | Place::Asked
            ));
        }
        let motor = if self.native.is_some()
            && self.front == Who::Us
            && !self.options.silent
            && self.playing.is_none()
            && !self.dark
        {
            self.window.desk.borrow().motors()
        } else {
            [false; 4]
        };
        for (i, on) in motor.into_iter().enumerate() {
            if self.motor[i] != on {
                use hn_abi::InputHost;
                let (left, right) = if on { (19500, 13500) } else { (0, 0) };
                self.input.rumble(i, left, right);
                self.motor[i] = on;
            }
        }
        for outcome in outcomes {
            if self.carry_out(outcome) {
                return Ok(true);
            }
        }
        self.load_ahead();
        Ok(false)
    }

    /// Loads what the players will probably play next, or gives it up.
    fn load_ahead(&mut self) {
        if self.ahead_looked.elapsed() < AHEAD_LOOKS {
            return;
        }
        self.ahead_looked = Instant::now();
        let free = self.playing.is_none()
            && !self.behind.is_busy()
            && self.preparing.is_none()
            && self.front == Who::Us
            && !self.dark
            && self.reseat.is_done();
        let (now, desk, window) = (self.now(), &self.window.desk, &self.window);
        self.ahead.epoch = self.epoch;
        self.ahead.look(self.options, now, free, || {
            let (mut request, untouched) = desk.borrow_mut().next_match()?;
            request.output.screen = window.display();
            // The lobby moves to another screen, and Play would fit the picture to it: `start` does then.
            let screen = live::display(request.output.screen);
            (screen == desk.borrow().screen).then_some((request, untouched))
        });
    }

    /// Somebody has opened Halo a second time, and wants to see the one that is open.
    fn look_at_the_door(&mut self) {
        if !self.only.is_called() {
            return;
        }
        let game = self.playing.as_ref().filter(|m| m.shown);
        let game = game.map(|m| m.helper.child.id());
        if game.is_none() {
            self.window.show();
            self.forward.asked(self.now());
        }
        self.only.answer(game.unwrap_or(std::process::id()));
    }

    /// Whether another app is in front of the lobby. The page for connecting a controller has its own way back.
    fn look_in_front(&mut self, there: Option<&[Device]>) -> (Who, Place) {
        let now = self.now();
        let who = if self.script.is_some() {
            Who::Us
        } else {
            let game = self.playing.as_ref().map(|m| m.helper.child.id());
            let left = self.behind.ending.as_ref().map(|m| m.helper.child.id());
            self.others.look(self.app.isActive(), game, left)
        };
        self.front = who;
        if let Some(game) = &self.playing {
            let runs = others::runs(game.helper.child.id());
            self.other_game.look(who, &self.others, runs, now);
        }
        if self.playing.as_ref().is_some_and(|m| !m.shown) {
            // It loads behind the question. Then it stands still with its menu open, and a button brings it to the front.
            let mut desk = self.window.desk.borrow_mut();
            desk.question_over_loading(who == Who::Question);
        }
        let (Some(_), Some(there)) = (&self.native, there) else {
            self.covered = Covered::default();
            return (Who::Us, Place::Front);
        };
        let asking = self.bluetooth.1 == Bluetooth::Asking;
        let back = self.question.look(who, asking, now);
        let place = self.covered.look(who, there, now);
        if back || place == Place::Called {
            self.window.show();
            self.forward.asked(now);
        }
        if self.forward.look(who, now) {
            forward::open_again();
        }
        (who, place)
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
        // As soon as macOS knows it as an app.
        game.agreed = game.agreed || live::give_way_to(game.helper.id());
        if !game.shown && lines.iter().any(|l| l == SHOWN) {
            game.shown = true;
            live::give_way_to(game.helper.id());
            self.window.hide();
            self.app
                .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        }
        if let Some(screen) = lines.iter().rev().find_map(|l| onscreen::named(l)) {
            self.window.come_back_on(screen);
        }
        let players = again(&lines, ended);
        if !game.again && players == Some(Again::Page) {
            // The loading page comes over the match's window, which goes then. Without this the desktop would be seen.
            game.again = true;
            self.loading_page();
            self.to_front();
            return Ok(());
        }
        if lines.iter().any(|l| l == HANDED_OVER) {
            self.behind.ending = self.playing.take().map(|game| Ending {
                helper: game.helper,
                game: game.request.game,
                log: game.log,
                since: Instant::now(),
            });
            let now = self.now();
            let private = &self.options.folders.private;
            let log = self.behind.ending.as_ref().map(|e| e.log.as_path());
            self.left_out |= log.is_some_and(|log| left_out::collect(log, private) > 0);
            let mut desk = self.window.desk.borrow_mut();
            let seats = desk.returned(0, now);
            if std::mem::take(&mut self.left_out) {
                desk.also(hn_menu::LEFT_OUT);
            }
            drop(desk);
            self.back(seats);
            return Ok(());
        }
        let Some(code) = ended else { return Ok(()) };
        let request = game.request.clone();
        // The next match writes over it.
        if !matches!(code, 0 | RESTART | VOID) && game.log.ends_with(LAST_LOG) {
            keep_log(&game.log, &request.game);
        }
        if !matches!(code, 0 | RESTART | VOID) {
            pipelines::read_again(&self.options.folders.private, &request.game);
        }
        let end = MatchEnd::of(game.shown, code, &game.log);
        let (shown, again) = (game.shown, game.again);
        let ahead = game.ahead;
        self.left_out |= left_out::collect(&game.log, &request.private) > 0;
        self.playing = None;
        if players == Some(Again::Start) {
            let request = self.window.desk.borrow_mut().again(&request);
            if self.script.is_some() {
                // The scripts go on with the next number.
                self.epoch += 1;
            }
            // The loading page, not the Mac's desktop, until the match's window is there again.
            if !again {
                self.loading_page();
                self.to_front();
            }
            self.start(request);
        } else if falls_back(ahead, shown, code, &end) {
            // Nobody has seen it, and nothing was played.
            eprintln!("lobby: the match that was loaded ahead ended with {code}; it starts again");
            self.start(request);
        } else {
            let now = self.now();
            let mut desk = self.window.desk.borrow_mut();
            let seats = match end {
                MatchEnd::Refused => desk.refused(now),
                MatchEnd::NotStarted(why) => desk.not_started(&why, now),
                MatchEnd::Left => desk.returned(code, now),
            };
            if let Some(room) = desk.front.menu().filter(|_| !shown) {
                // Called off before anybody saw it.
                room.played = false;
            }
            // Why a match stopped is more important.
            if std::mem::take(&mut self.left_out) && code == 0 {
                desk.also(hn_menu::LEFT_OUT);
            }
            drop(desk);
            self.back(seats);
        }
        Ok(())
    }
    /// Looks after the match that was left. The players have the lobby meanwhile.
    fn look_behind(&mut self) -> HostResult<()> {
        let Some(over) = self.behind.look(PATIENCE_BEHIND)? else {
            return Ok(());
        };
        let now = self.now();
        let words = self.record(&over);
        self.window.desk.borrow_mut().last_match_ended(words, now);
        if let Some(next) = over.next {
            if self.front.may_be_covered() {
                let next = self.window.desk.borrow_mut().after_waiting(next);
                if let Some(next) = next {
                    self.start(next);
                }
            } else {
                // They have gone to another game meanwhile. A match does not come over that by itself.
                self.window.desk.borrow_mut().stop_waiting();
            }
        }
        Ok(())
    }
    /// Keeps what it said if it did not end well.
    fn record(&self, over: &Over<LaunchRequest>) -> Option<&'static str> {
        let words = trouble(over.code)?;
        if over.log.ends_with(LAST_LOG) {
            keep_log(&over.log, &over.game);
        }
        pipelines::read_again(&self.options.folders.private, &over.game);
        Some(words)
    }
    /// "Quit" while the last match still finishes: Halo is gone for whoever looks, but this program waits for that. True
    /// when somebody has opened Halo again meanwhile.
    fn finish_unseen(&mut self, quit: &Quit) -> HostResult<bool> {
        if !self.behind.is_busy() {
            return Ok(false);
        }
        self.behind.next = None;
        self.window.desk.borrow_mut().stop_waiting();
        self.native = None;
        self.preparing = None;
        self.window.hide();
        self.app.hide(None);
        self.app
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let mut away = false;
        loop {
            live::events(0.03);
            if let Some(over) = self.behind.look(PATIENCE_BEHIND)? {
                self.record(&over);
                return Ok(false);
            }
            let front = self.app.isActive();
            away |= !front;
            if away && front || self.only.is_called() {
                break;
            }
        }
        quit.forget();
        self.window.desk.borrow_mut().take_outcomes();
        self.app.unhide(None);
        self.other_game = OtherGame::default();
        self.back(vec![]);
        Ok(true)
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
            kind: d.kind,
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
    /// Unless the match ended by itself while somebody plays another game: that stays in front.
    fn to_front(&self) {
        self.app
            .setActivationPolicy(NSApplicationActivationPolicy::Regular);
        comes_back(
            &self.other_game,
            || self.window.show_after_match(),
            || self.window.show_behind(),
        );
        if self.script.is_some() {
            println!("[lobby] on top at {}", live::unix_ms());
            self.comes.set(true);
        }
    }

    /// Hands over to a match. When it cannot start, the lobby says why and stays.
    fn start(&mut self, request: LaunchRequest) {
        let Some(mut request) = self.behind.ask(request) else {
            return self.window.desk.borrow_mut().wait_for_last();
        };
        self.window.desk.borrow_mut().stop_waiting();
        request.output = Output {
            screen: self.window.display(),
            sound: onscreen::sound(),
        };
        // Whoever switched the TV on, moved Halo, or changed the picture meanwhile gets that one.
        let screen = live::display(request.output.screen);
        let mut desk = self.window.desk.borrow_mut();
        if screen != desk.screen {
            desk.screen = screen;
            desk.fit(&mut request);
        }
        drop(desk);
        if self.native.is_some() || self.script.is_some() {
            self.held = live::devices(self.native.as_ref(), &self.input);
            self.held
                .iter_mut()
                .for_each(|d| d.pad = Default::default());
            self.native = None;
        }
        self.other_game = OtherGame::default();
        if self.script.is_some() {
            self.even.say();
        }
        match start_match(self.options, self.epoch, request, &mut self.ahead) {
            Ok(game) => {
                self.window.make_ordinary();
                self.playing = Some(game);
                self.loading_page();
            }
            Err(e) => {
                let now = self.now();
                self.window.desk.borrow_mut().not_started(&e.0, now);
                self.back(vec![]);
            }
        }
    }

    fn loading_page(&self) {
        let mut desk = self.window.desk.borrow_mut();
        if let Some(room) = desk.front.menu() {
            (room.in_game, room.show_menu, room.stopping) = (true, false, false);
            room.busy_text = "Loading…".into();
        }
    }

    /// True for quitting.
    fn carry_out(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Launch(request) => self.start(*request),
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
            Outcome::StopWaiting => {
                self.behind.next = None;
                self.window.desk.borrow_mut().stop_waiting();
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

    fn log(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hn-lobby-{name}-{}.log", std::process::id()))
    }
    fn shell(words: &str, log: &Path) -> Helper {
        Helper::start(Command::new("/bin/sh").args(["-c", words]), log).unwrap()
    }

    /// A match that was left, played by a shell.
    fn left(words: &str, log: &Path) -> Behind<&'static str> {
        Behind {
            ending: Some(Ending {
                helper: shell(words, log),
                game: "halo3".into(),
                log: log.into(),
                since: Instant::now(),
            }),
            next: None,
        }
    }
    fn wait(behind: &mut Behind<&'static str>, limit: Duration) -> Over<&'static str> {
        loop {
            if let Some(over) = behind.look(limit).unwrap() {
                return over;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_match_that_was_left_writes_its_film_and_only_then_the_next_one_starts() {
        let (file, film) = (log("left"), log("film"));
        let _ = std::fs::remove_file(&film);
        let words = format!("sleep 0.4; echo film > '{}'", film.display());
        let mut behind = left(&words, &file);
        assert_eq!(
            behind.ask("the next match"),
            None,
            "not beside the last one"
        );
        assert!(behind.look(PATIENCE_BEHIND).unwrap().is_none());
        assert!(!film.exists());
        let over = wait(&mut behind, PATIENCE_BEHIND);
        assert!(film.exists(), "all of it was written");
        assert_eq!((over.code, over.next), (Some(0), Some("the next match")));
        assert_eq!(trouble(over.code), None);
        assert_eq!(behind.ask("another"), Some("another"));
        std::fs::remove_file(film).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    /// If the next match started any earlier, the old one's checkpoint would come after it has looked for one.
    #[test]
    fn a_match_that_is_started_again_has_written_its_last_checkpoint_before() {
        let (file, save) = (log("again"), log("again-save"));
        let _ = std::fs::remove_file(&save);
        let words = format!(
            "echo '{AGAIN}'; sleep 0.4; echo checkpoint > '{}'; exit {RESTART}",
            save.display()
        );
        let mut old = shell(&words, &file);
        let mut pages = 0;
        loop {
            let (lines, ended) = old.listen().unwrap();
            match again(&lines, ended) {
                Some(Again::Start) => break,
                Some(Again::Page) => {
                    pages += 1;
                    assert!(!save.exists(), "it still has something to write");
                }
                None => {}
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(save.exists(), "all of it was written");
        assert!(is_gone(old.child.id() as libc::pid_t));
        assert_eq!(pages, 1);
        std::fs::remove_file(save).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn an_engine_that_hangs_is_ended_and_the_lobby_says_so() {
        let file = log("hangs");
        let mut behind = left("trap '' TERM; while :; do sleep 0.1; done", &file);
        let pid = behind.ending.as_ref().unwrap().helper.child.id();
        behind.ask("the next match");
        let over = wait(&mut behind, Duration::from_millis(300));
        assert!(is_gone(pid as libc::pid_t));
        assert_eq!((over.code, over.next), (None, Some("the next match")));
        assert!(trouble(over.code).unwrap().contains("stopped it"));
        // One that says itself that it gives up.
        let over = wait(&mut left("exit 1", &file), PATIENCE_BEHIND);
        assert!(trouble(over.code).is_some());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_match_that_ends_by_itself_leaves_another_game_in_front() {
        let way = |front| {
            let mut other = OtherGame::default();
            for look in 0..100 {
                other.look(front, &Others::default(), true, f64::from(look) * 0.03);
            }
            let came = Cell::new(None);
            comes_back(&other, || came.set(Some(true)), || came.set(Some(false)));
            came.get()
        };
        assert_eq!(way(Who::PerhapsGame), Some(false), "the lobby covers it");
        for front in [Who::Us, Who::Question, Who::App, Who::Settings] {
            assert_eq!(way(front), Some(true), "{front:?}");
        }
    }

    #[test]
    fn command_q_and_the_dock_save_the_chosen_game() {
        use hn_menu::MatchPlan;
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let halo = std::env::var_os("HN_HALO_FOLDER")
            .map_or_else(|| home.join("Desktop/Projects/Halo"), Into::into);
        let folder = std::env::temp_dir().join(format!("hn-command-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let games = halo.join("Library/Halo The Master Chief Collection");
        let places = Places::open(&folder, &games).unwrap();
        let data = Arc::new(CollectionData::load(halo.join("work/build/Content.json")).unwrap());
        let kept = || MatchPlan::from_memory(data.clone(), places.recall().0, places.creations());
        places.remember(&kept(), true).unwrap();
        let screen = hn_menu::Screen {
            width: 3840,
            height: 2160,
            hz: 120,
        };
        let mut desk = Desk::new(data.clone(), places.clone(), screen, 0.);
        for report in [Report::WarmUp, Report::Ready] {
            desk.line(&report.to_line(), 0.).unwrap();
        }
        let before = kept().game_id;
        desk.front.menu().unwrap().plan.change_title(before + 1);
        let (desk, quit) = (RefCell::new(desk), Quit::default());
        assert!(!leaves(false, &quit, &desk));
        assert_eq!(kept().game_id, before);
        quit.ask();
        assert!(leaves(false, &quit, &desk));
        assert_eq!(kept().game_id, before + 1);
        assert!(desk.borrow_mut().take_outcomes().is_empty(), "asked once");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_a_helper_says_never_lands_in_what_a_link_leads_to() {
        let (file, precious) = (log("link"), log("precious"));
        std::fs::write(&precious, "the player's").unwrap();
        let _ = std::fs::remove_file(&file);
        std::os::unix::fs::symlink(&precious, &file).unwrap();
        let mut helper = shell("echo hello", &file);
        while helper.listen().unwrap().1.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read(&precious).unwrap(), b"the player's");
        assert_eq!(std::fs::read(&file).unwrap(), b"hello\n");
        std::fs::remove_file(file).unwrap();
        std::fs::remove_file(precious).unwrap();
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
    fn the_reason_a_match_did_not_start_is_found_in_its_log() {
        let file = log("reason");
        let words = "echo '[app] a line'; echo 'stopped: m70.map: No such file' >&2; exit 1";
        let mut helper = shell(words, &file);
        while helper.listen().unwrap().1.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(reason(&file).unwrap(), "m70.map: No such file");
        std::fs::write(&file, "[app] nothing wrong\n").unwrap();
        assert_eq!(reason(&file), None);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(reason(&file), None);
    }

    /// Whoever plays never gets the strict kind, and a check that goes through the lobby always does.
    #[test]
    fn a_match_from_the_lobby_is_as_strict_as_the_lobby() {
        for strict in [false, true] {
            let game = ["--game", "/g"].map(String::from);
            let mut options = Options::read(&game).unwrap();
            options.strict = strict;
            let command = match_command(&options, 0, Path::new("/p/Match.json")).unwrap();
            assert_eq!(command.get_args().any(|a| a == "--strict"), strict);
        }
    }

    #[test]
    fn files_that_never_answer_do_not_keep_the_lobby() {
        let folder = std::env::temp_dir().join(format!("hn-refusals-{}", std::process::id()));
        let rules = folder.join("game/haloreach/game_variants");
        std::fs::create_dir_all(&rules).unwrap();
        // A pipe that nobody writes into: whoever opens it waits for ever.
        let pipe = rules.join("a.bin");
        let made = Command::new("/usr/bin/mkfifo").arg(pipe).status();
        assert!(made.unwrap().success());
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let halo = home.join("Desktop/Projects/Halo");
        let data = CollectionData::load(halo.join("work/build/Content.json")).unwrap();
        let game = halo.join("Library/Halo The Master Chief Collection");
        let places = Places::open(&folder.join("private"), &game).unwrap();
        let (sender, done) = channel();
        let there = folder.join("game");
        std::thread::spawn(move || {
            let private = places.private().to_owned();
            let mut refusals = Refusals::begin(&data, there, private);
            let screen = hn_menu::Screen {
                width: 3840,
                height: 2160,
                hz: 120,
            };
            let mut desk = Desk::new(data, places, screen, 0.);
            let began = Instant::now();
            let mut said = vec![Report::WarmUp.to_line(), Report::Ready.to_line()];
            let mut slowest = Duration::ZERO;
            while !desk.ready() {
                let turn = Instant::now();
                for line in refusals.turn(&mut desk, std::mem::take(&mut said)) {
                    desk.line(&line, 0.).unwrap();
                }
                slowest = slowest.max(turn.elapsed());
                std::thread::sleep(Duration::from_millis(5));
            }
            let all = desk.front.room().plan.data.fits.is_none();
            let _ = sender.send((all, began.elapsed(), slowest));
        });
        let opened = done.recv_timeout(Duration::from_secs(10));
        std::fs::remove_dir_all(&folder).unwrap();
        let (all, after, slowest) = opened.expect("the lobby waits for the files");
        assert!(all, "everything is offered");
        assert!(after >= Duration::from_millis(900) && after < Duration::from_secs(5));
        assert!(slowest < Duration::from_millis(500), "the page stood still");
    }

    #[test]
    fn a_sound_service_that_hangs_does_not_keep_the_page() {
        let (answers, waits) = channel::<String>();
        let waits = Arc::new(std::sync::Mutex::new(waits));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut heard = Heard::default();
        let mut turn = |later: Duration| {
            let (waits, asked) = (waits.clone(), asked.clone());
            heard.asked = heard.asked.and_then(|at| at.checked_sub(later));
            heard.look(move || {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                waits.lock().unwrap().recv().unwrap()
            })
        };
        let began = Instant::now();
        for _ in 0..50 {
            assert_eq!(turn(2 * SOUND), None);
        }
        assert!(began.elapsed() < Duration::from_secs(5));
        answers.send("LG TV".into()).unwrap();
        let name = loop {
            if let Some(name) = turn(Duration::ZERO) {
                break name;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(name, "LG TV");
        let asked = asked.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(asked, 1, "one question at a time");
    }

    #[test]
    fn a_fault_of_a_match_loaded_ahead_costs_nobody_a_match() {
        let left = MatchEnd::Left;
        let no_start = MatchEnd::NotStarted("missing".into());
        assert!(falls_back(true, false, VOID, &left));
        assert!(falls_back(true, false, 71, &no_start));
        // The game does not play these rules there, which it would say again.
        assert!(!falls_back(true, false, 1, &MatchEnd::Refused));
        // Called off, already played, or started in the ordinary way.
        assert!(!falls_back(true, false, 0, &left));
        assert!(!falls_back(true, true, 71, &left));
        assert!(!falls_back(false, false, 71, &no_start));
    }

    #[test]
    fn a_match_that_the_game_refused_is_known_from_its_log() {
        let file = log("refused");
        // The last two lines of Freeze Tag on Anchor 9 with "Deepscream 9", 28 December.
        let end = "reason 4 map and game incompatible";
        let said =
            format!("[mcc] the engine ends, {end}\nstopped: the match ended by itself, {end}\n");
        std::fs::write(&file, said).unwrap();
        for shown in [true, false] {
            assert_eq!(MatchEnd::of(shown, 1, &file), MatchEnd::Refused);
        }
        assert_eq!(MatchEnd::of(true, 0, &file), MatchEnd::Left);
        std::fs::write(&file, "stopped: m70.map: No such file\n").unwrap();
        let why = MatchEnd::NotStarted("m70.map: No such file".into());
        assert_eq!(MatchEnd::of(false, 1, &file), why);
        assert_eq!(MatchEnd::of(true, 1, &file), MatchEnd::Left);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn what_a_stopped_match_said_outlives_the_next_one() {
        let folder = std::env::temp_dir().join(format!("hn-stopped-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let last = folder.join(LAST_LOG);
        let kept = || {
            let mut all: Vec<_> = std::fs::read_dir(folder.join("Stopped matches"))
                .unwrap()
                .map(|item| std::fs::read_to_string(item.unwrap().path()).unwrap())
                .collect();
            all.sort();
            all
        };
        for n in 10..23 {
            std::fs::write(&last, format!("stop 71: missing {n}")).unwrap();
            keep_log(&last, "haloreach");
            std::thread::sleep(Duration::from_millis(2));
        }
        // The next match begins its own.
        std::fs::write(&last, "").unwrap();
        let newest: Vec<_> = (13..23).map(|n| format!("stop 71: missing {n}")).collect();
        assert_eq!(kept(), newest);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A private folder in which so many matches stopped, and its folder for what they said.
    fn stops(name: &str, before: impl Fn(&Path), many: usize) -> PathBuf {
        let private = std::env::temp_dir().join(format!("hn-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&private);
        std::fs::create_dir_all(private.join("theirs")).unwrap();
        before(&private);
        std::fs::write(private.join(LAST_LOG), "stop 71").unwrap();
        for _ in 0..many {
            keep_log(&private.join(LAST_LOG), "halo4");
            std::thread::sleep(Duration::from_millis(2));
        }
        private
    }
    #[test]
    fn no_log_behind_a_link_is_cleared_away() {
        let old = |n: usize| format!("17664000000{n:02} halo3.log");
        let private = stops(
            "linked",
            |private| {
                for n in 0..12 {
                    std::fs::write(private.join("theirs").join(old(n)), "x").unwrap();
                }
                std::os::unix::fs::symlink("theirs", private.join("Stopped matches")).unwrap();
            },
            1,
        );
        let left = std::fs::read_dir(private.join("theirs")).unwrap().count();
        assert_eq!(left, 12, "all of theirs, and nothing of ours");
        std::fs::remove_dir_all(private).unwrap();
    }
    #[test]
    fn only_our_own_logs_are_cleared_away() {
        let theirs = [
            "2026 notes.log",
            "2026 halo3.log",
            "1766400000000 notes.log",
            "1766400000000 halo3 again.log",
            "+766400000000 halo3.log",
        ];
        let private = stops(
            "named",
            |private| {
                let folder = private.join("Stopped matches");
                std::fs::create_dir_all(&folder).unwrap();
                for name in theirs {
                    std::fs::write(folder.join(name), "x").unwrap();
                }
                // One with our name that is a link.
                let link = folder.join("1766400000000 halo3.log");
                std::os::unix::fs::symlink("../theirs", link).unwrap();
            },
            STOPPED + 1,
        );
        let folder = private.join("Stopped matches");
        for name in theirs.into_iter().chain(["1766400000000 halo3.log"]) {
            assert!(
                folder.join(name).is_symlink() || folder.join(name).is_file(),
                "{name}"
            );
        }
        let all = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(all, theirs.len() + 1 + STOPPED);
        std::fs::remove_dir_all(private).unwrap();
    }

    #[test]
    fn everybody_ends_before_the_mac_logs_out() {
        let file = log("all");
        let words = "sleep 60 & echo $!; wait";
        let mut two = [shell(words, &file), shell(words, &file)];
        let below: Vec<libc::pid_t> = two
            .iter_mut()
            .map(|helper| {
                loop {
                    if let Some(line) = helper.listen().unwrap().0.pop() {
                        break line.parse().unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
            .collect();
        end_all();
        for pid in below {
            assert!(is_gone(pid));
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_match_saves_before_the_mac_logs_out() {
        let (file, left) = (log("logs-out"), log("last-checkpoint"));
        let _ = std::fs::remove_file(&left);
        let mut command = Command::new(std::env::current_exe().unwrap());
        let name = "last_words::tests::a_match_that_is_told_to_end";
        let words = ["--exact", name, "--ignored", "--nocapture"];
        command.args(words).env("HN_LEFT", &left);
        let mut helper = Helper::start(&mut command, &file).unwrap();
        let began = Instant::now();
        while !helper
            .listen()
            .unwrap()
            .0
            .iter()
            .any(|l| l.contains("listening"))
        {
            assert!(began.elapsed() < Duration::from_secs(20), "it never began");
            std::thread::sleep(Duration::from_millis(5));
        }
        end_all();
        let kept = std::fs::read_to_string(&left);
        assert_eq!(kept.unwrap(), "the last checkpoint");
        std::fs::remove_file(left).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn whoever_opens_the_app_is_told_why_there_is_no_menu() {
        let there = std::env::temp_dir();
        let moved = there.join("hn games that were moved");
        // What the menu itself says then, which is no help to a player.
        let why = Places::open(&there.join("hn-excuse"), &moved)
            .err()
            .unwrap();
        let words = excuse(&moved, &why);
        assert!(words.contains(moved.to_str().unwrap()), "{words}");
        assert!(!words.contains("os error"), "{words}");
        // Anything else is told as it is.
        let words = excuse(&there, "Content.json: No such file");
        assert!(words.contains("Content.json: No such file"), "{words}");
        // A lobby that hangs has the lock, and a fresh copy of the app would find the same one.
        let words = excuse(&there, only::NO_ANSWER);
        assert!(words.contains("restart your Mac"), "{words}");
        assert!(!words.contains("fresh copy"), "{words}");
    }

    /// To kill is only an order: whoever got it is gone a moment later, which took up to a second on a busy Mac. Whoever did
    /// not get it sleeps for a minute.
    fn is_gone(pid: libc::pid_t) -> bool {
        let asked = Instant::now();
        // SAFETY: signal 0 only asks whether there is such a process.
        while unsafe { libc::kill(pid, 0) } == 0 {
            if asked.elapsed() > Duration::from_secs(20) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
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
        // What it started itself, such as the warm-up of a game, does not work on for nobody.
        for words in ["", "trap '' TERM; "] {
            let words = format!("{words}sleep 60 & echo $!; while :; do wait; done");
            let mut helper = shell(&words, &file);
            let below = loop {
                if let Some(line) = helper.listen().unwrap().0.pop() {
                    break line.parse().unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(lives(below));
            drop(helper);
            assert!(is_gone(below as libc::pid_t), "{words}");
        }
        std::fs::remove_file(file).unwrap();
    }
}
