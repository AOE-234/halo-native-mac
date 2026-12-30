//! Puts the parts together, in the order they need each other, and plays one match.
use crate::{
    TURNS, ahead, apart,
    bar::Quit,
    class::InFront,
    classic,
    games::{self, Bind, Game, Steps},
    helpers,
    last_words::{self, Played, Saves},
    left_out, live,
    lobby::SHOWN,
    metal, note,
    onscreen::{self, Farewell, Unveil, Watch, open_window, screen as screen_of},
    options::Options,
    pace::Tally,
    pause::{Choice, Pause},
    pictures::Album,
    pipelines, read, settle, shader_compiler,
    steps::{self, Pads},
};
use hn_abi::{
    D3D11Backend, HostError, HostResult, ImageLoader, MccHost, Win32Host, loud_stop,
    memory::{MemoryRange, Protection},
    services::{AudioOutput, GraphicsObjects, MatchState, PadState},
    stop,
};
use hn_audio::{AudioServices, XAudioHost};
use hn_d3d11::Direct3D;
use hn_image::Loader;
use hn_input::{Input, Native, Script, xinput};
use hn_mcc::{Engine, Extra, Folders, Mcc, Parts, SaveResult, on_game_thread};
use hn_menu::{Checkpoints, Ended, NOT_ALLOWED, Places, Progress, Report, new_file};
use hn_metal::{archive::Archive, every_copy, gpu::Gpu};
use hn_present::{
    GameWindow, MetalPresenter, Screen, Setup as ScreenSetup,
    framelog::{Columns, write_csv},
};
use hn_shaders::texts::TextShaders;
use hn_win32::{MappedFolder, Setup, Windows};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, ns_string};
use objc2_metal::MTLDevice;
use std::{
    cell::OnceCell,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    time::{Duration, Instant, SystemTime},
};

/// The game's name for the folder of the collection, as in `C:\Halo`.
const NAME: &str = "Halo";
/// The screen a match in a window needs, unless the menu asked for it: that takes the screen as it is.
pub const HZ: f64 = 120.0;
/// The exit code that asks the menu for the same match again.
pub const RESTART: i32 = 80;
/// The match prints this when the players go back and it has let go of the controllers. It finishes behind the lobby.
pub const HANDED_OVER: &str = "[app] the lobby has the screen and the controllers";
/// The match prints this when its players start it again and its engine has ended. The lobby's loading page may come.
pub const AGAIN: &str = "[app] the same match again: the lobby has the screen";
/// So long the lobby has to come to the front after a match that is over.
const COMES: Duration = Duration::from_secs(3);
/// An engine that has not ended after this time does not end any more.
pub const LEAVING: Duration = Duration::from_secs(30);
/// Why a match ends then.
const LOGS_OUT: &str = "the Mac logs out";
/// `--yield` needs a Mac that nobody has touched for this many seconds.
const ALONE: f64 = 120.0;

/// For what lives as long as the program.
fn keep<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}

struct Loaded {
    folders: Folders,
    input: Arc<Input>,
    audio: &'static XAudioHost,
    engine: MemoryRange,
}

/// How loud the match is at its beginning.
fn gain(o: &Options) -> f32 {
    if o.silent {
        0.0
    } else if o.request.is_some() {
        f32::from(o.volume) / 100.0
    } else if o.mute {
        0.0
    } else {
        1.0
    }
}

/// Windows, sound, controllers and the engine with its companions, up to where the engine's own code could run.
fn load(o: &Options, waiting: Option<&ahead::Waiting>) -> HostResult<Loaded> {
    let game = games::by_id(&o.engine)?;
    let images = game.images()?;
    let folders = Folders::open(&o.folders.private, &o.folders.game)?;
    let folders = match waiting {
        Some(waiting) => waiting.folders(folders),
        None => folders,
    };
    let paths = (game.verify)(folders.game())?;

    (game.provide)();
    hn_win32::provide(&hn_eh::functions());
    for part in [
        hn_d3d11::dxgi::D3D11_DLL,
        hn_d3d11::dxgi::DXGI_DLL,
        shader_compiler::FUNCTIONS,
    ] {
        hn_win32::provide(part);
    }
    let input = Arc::new(Input::new());
    xinput::install(input.clone());
    let services = AudioServices {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
    };
    // A windowed lobby match keeps speakers open even at 0% so volume can be raised live in the pause menu,
    // while an explicit CLI `--mute` or `--quiet-speakers` always forces the silent output.
    let output = match o.uses_silent_audio() {
        true => AudioOutput::Silent,
        false => AudioOutput::Speakers,
    };
    hn_audio::set_user_volume(gain(o));
    onscreen::hear(o);
    let audio = XAudioHost::new(services).install(output)?;
    (game.sound)(services);

    let own = folders.clone();
    let user_folder = own_folder(&folders, "Windows")?;
    if waiting.is_none() {
        own_folder(&folders, "Saved games")?;
    }
    let place = |path: &PathBuf| -> HostResult<(String, String)> {
        let below = path
            .strip_prefix(folders.game())
            .map_err(|_| HostError(format!("{} is not in the game's folder", path.display())))?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok((
            name.into_owned(),
            below.to_string_lossy().replace('/', "\\"),
        ))
    };
    let mut mapped = vec![MappedFolder {
        windows: hn_mcc::DRIVE.into(),
        root: folders.private().into(),
        on_this_mac: Box::new(move |path| own.on_this_mac(path)),
    }];
    // The one folder the game makes among its own files, which nobody may change.
    if let Some(below) = game.sound_settings {
        mapped.push(sound_settings(&folders, format!(r"C:\{NAME}\{below}"))?);
    }
    if game.id == "halo2" {
        mapped.push(classic::game_drive(folders.game(), folders.private()));
    }
    hn_win32::install(Setup {
        turns: &TURNS,
        name: NAME.into(),
        game_folder: folders.game().into(),
        user_folder,
        command_line: "mcc.exe".into(),
        module_paths: paths.iter().map(place).collect::<HostResult<_>>()?,
        mapped,
    })?;

    let engine = game.bind(Bind {
        paths: &paths,
        images,
        services,
        output,
        root: folders.game(),
    })?;
    let index = Loader.image(engine.address).and_then(|i| i.thread_index());
    let index = index.ok_or_else(|| HostError("the engine has no thread data".into()))?;
    steps::set_engine(index, game.steps);
    (game.loaded)(o);
    Ok(Loaded {
        folders,
        input,
        audio,
        engine,
    })
}

/// Runs the companions' own start-up code, then the engine's. What Windows does when it loads them.
fn start_code(game: &'static Game) -> HostResult<()> {
    on_game_thread(&TURNS, |ctx| game.attach(ctx))?
}

/// `hn-app files`: the engine's reading of its rule and layout files, against today's.
pub fn check_files(listing: &str, o: &Options) -> HostResult<()> {
    let listing = String::from_utf8_lossy(&read(Path::new(listing))?).into_owned();
    let loaded = load(o, None)?;
    start_code(games::by_id("halo3")?)?;
    let began = Instant::now();
    let (base, folders) = (loaded.engine.address, loaded.folders);
    let equal = on_game_thread(&TURNS, move |ctx| {
        // SAFETY: the registers of this new game thread, which holds the turn, and an engine that has started.
        let engine = unsafe { Engine::new(ctx, &Loader, base) };
        hn_h3::listing::check(engine, &folders, &listing)
    })??;
    println!(
        "{equal} of {} files read by the engine as today, in {} ms",
        hn_h3::listing::FILES,
        began.elapsed().as_millis()
    );
    Ok(())
}

/// The copies of every size, which are the same for all games. The driver keeps their programs, so a match that the menu
/// starts does not repeat them.
fn every_copy() -> HostResult<usize> {
    let device = hn_metal::device().map_err(metal)?;
    let gpu = Gpu::new(device, every_copy::shapes().map_err(metal)?).map_err(metal)?;
    objc2::rc::autoreleasepool(|_| every_copy::run(&gpu)).map_err(metal)
}

/// The warm-up of these games, and nothing else. The driver keeps what it made. All in this one process, and no other one
/// makes programs beside it: Metal has a file for each process, and a match finds only the first. Threads share it.
pub fn warm(o: &Options, games: &[&'static Game]) -> HostResult<()> {
    let one = |game: &'static Game| -> HostResult<()> {
        let archive = pipelines::described(o, game)?;
        let done = (game.warm)(&archive, &pipelines::folder(o, game))?;
        note(&format!("{}: {done} operations", game.id));
        Ok(())
    };
    std::thread::scope(|scope| {
        let copies = scope.spawn(every_copy);
        let lists: HostResult<Vec<()>> = pipelines::at_once(games, one).into_iter().collect();
        let copies = copies
            .join()
            .map_err(|_| HostError("the copies of every size".into()))??;
        note(&format!("copies of every size: {copies} operations"));
        lists.map(drop)
    })?;
    hn_d3d11::own_pipelines(hn_metal::device().map_err(metal)?).map_err(metal)?;
    presenters(o)?;
    settle::wait();
    Ok(())
}

/// What brings the pictures to the screen has a pipeline of its own, the same with and without a window.
fn presenters(o: &Options) -> HostResult<()> {
    for window in [false, true] {
        presenter(&Options {
            window,
            ..o.clone()
        })?;
    }
    Ok(())
}

/// Did the menu's warm-up of this game leave everything in the driver's keeping?
fn is_warm(o: &Options, game: &Game) -> HostResult<bool> {
    let note = o.folders.private.join("Warmed up").join(game.id);
    let name = pipelines::name(o, game)?;
    Ok(settle::keeps_something() && std::fs::read_to_string(note).is_ok_and(|old| old == name))
}

/// Writes down that this is warm. Not in a folder that is a link: what lies there is somebody else's, and the next start
/// only warms up once more.
fn note_warm(note: &Path, name: &str) -> std::io::Result<()> {
    if note.parent().is_some_and(Path::is_symlink) {
        return Ok(());
    }
    if let Some(folder) = note.parent() {
        std::fs::create_dir_all(folder)?;
    }
    new_file(note)?.write_all(name.as_bytes())
}

/// So many processes look the pipelines up, or one for each core: from ready files to the menu it takes 11.2 s with 6,
/// 5.3 to 6.1 with 10, 4.2 to 4.7 with 14 (work/reports/106). Each needs up to half a GB.
const LOOKERS: usize = 14;

/// The warm-up of the games in this program that this Mac's driver has not seen yet, in one process, and beside it some
/// that look up every pipeline of these games. Those make no programs, so the driver's stay in one file: made side by
/// side they are spread over several, and a match finds only a part of them (work/reports/57). Gives how many games there
/// were to do.
fn warm_all(o: &Options, games: &[&'static Game]) -> HostResult<usize> {
    let failed = |e: std::io::Error| HostError(format!("the warm-up: {e}"));
    let notes = o.folders.private.join("Warmed up");
    let kept = settle::keeps_something();
    let mut due = vec![];
    for &game in games {
        let (note, name) = (notes.join(game.id), pipelines::name(o, game)?);
        if !kept || std::fs::read_to_string(&note).map_or(true, |old| old != name) {
            due.push((game, note, name));
        }
    }
    if due.is_empty() {
        return Ok(0);
    }
    let games: Vec<&'static Game> = due.iter().map(|(game, ..)| *game).collect();
    let ids: Vec<&str> = games.iter().map(|game| game.id).collect();
    let mut work = vec![("warm", ids.join(","))];
    let lookers = std::thread::available_parallelism().map_or(1, |n| n.get().min(LOOKERS));
    for heap in pipelines::heaps(o, &games, lookers)? {
        let pieces: Vec<String> = heap.iter().map(ToString::to_string).collect();
        work.push(("look-up", pieces.join(",")));
    }
    let run = |(verb, what): &(&str, String)| -> HostResult<()> {
        let mut one = Command::new(std::env::current_exe().map_err(failed)?);
        one.args([verb, what.as_str()]);
        o.folders.words(&mut one);
        let status = helpers::mine(&mut one)
            .stdout(Stdio::null())
            .status()
            .map_err(failed)?;
        match status.success() {
            true => Ok(()),
            false => Err(HostError(format!("{verb} {what}: {status}"))),
        }
    };
    let work: Vec<_> = work.iter().collect();
    pipelines::at_once(&work, run)
        .into_iter()
        .collect::<HostResult<()>>()?;
    for (_, note, name) in &due {
        note_warm(note, name).map_err(failed)?;
    }
    Ok(due.len())
}

/// The games whose files pass `check`, and the names of the others: one that was removed or damaged does not lock the
/// rest. An error if none is left.
fn playable(
    games: Vec<&'static Game>,
    check: impl Fn(&Game) -> HostResult<()> + Sync,
) -> HostResult<(Vec<&'static Game>, Vec<String>)> {
    let (mut good, mut bad, mut why) = (vec![], vec![], None);
    let found = pipelines::at_once(&games, |game: &'static Game| check(game));
    for (game, found) in games.into_iter().zip(found) {
        match found {
            Ok(()) => good.push(game),
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "without {}: {e}", game.id);
                bad.push(game.id.into());
                why.get_or_insert(e);
            }
        }
    }
    match why {
        Some(e) if good.is_empty() => Err(e),
        _ => Ok((good, bad)),
    }
}

/// Reads the games' own files in `root`. While macOS asks about that folder this stands still. If it said no, every game
/// would seem to be missing: then the page says what is so.
fn read_games(
    root: &Path,
    games: Vec<&'static Game>,
    check: impl Fn(&Game) -> HostResult<()> + Sync,
) -> HostResult<(Vec<&'static Game>, Vec<String>)> {
    let refused = |e: std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    playable(games, check).map_err(|e| match std::fs::read_dir(root).is_err_and(refused) {
        true => HostError(NOT_ALLOWED.into()),
        false => e,
    })
}

/// `hn-app get-ready`: what the menu waits for. The driver keeps what it made, so the matches find it there.
pub fn get_ready(o: &Options) -> HostResult<()> {
    let tell = |report: Report| println!("{}", report.to_line());
    let all = || -> HostResult<()> {
        let games: Vec<&Game> = games::ALL.iter().filter(|g| g.is_linked()).collect();
        if games.is_empty() {
            return Err(HostError("this build has no game in it".into()));
        }
        let root = &o.folders.game;
        let (games, without) = read_games(root, games, |game| (game.verify)(root).map(drop))?;
        tell(Report::Read);
        if !without.is_empty() {
            tell(Report::Without(without));
        }
        let _alone = helpers::alone(&o.folders.private)?;
        let o = &Options {
            report: true,
            ..o.clone()
        };
        pipelines::ensure(o, &games)?;
        tell(Report::WarmUp);
        match warm_all(o, &games)? {
            // On an ordinary start the driver has all of it already.
            0 => presenters(o),
            // The warm-up has done that too, and waited for the driver.
            _ => Ok(()),
        }
    };
    match all() {
        Ok(()) => tell(Report::Ready),
        Err(e) => {
            tell(Report::Failed(e.0.clone()));
            return Err(e);
        }
    }
    Ok(())
}

/// Direct3D for the game. On a game thread, with the turn.
fn graphics(
    game: &'static Game,
    o: &Options,
    archive: &'static Archive,
    presenter: &'static MetalPresenter,
) -> HostResult<(&'static Direct3D, GraphicsObjects)> {
    let place = |address: u64| {
        NonNull::new(address as *mut u8).ok_or_else(|| HostError("memory at 0".into()))
    };
    let own_thread = game.classic.is_none() && o.graphics_thread.unwrap_or(game.graphics_thread);
    if own_thread {
        apart::start()?;
        note("Direct3D has a thread of its own");
    }
    let side = hn_d3d11::com::GameSide {
        address_of: match game.classic {
            Some(_) => Box::new(classic::method),
            None if own_thread => Box::new(apart::method),
            None => Box::new(|function| Loader.address_of(function)),
        },
        allocate: Box::new(move |size| {
            place(
                Windows
                    .allocate(None, size as u64, Protection::ReadWrite)?
                    .address,
            )
        }),
        free: Box::new(|at, _| {
            if let Err(e) = Windows.free(at.as_ptr() as u64) {
                loud_stop(&format!("Direct3D gave back memory it did not have: {e}"));
            }
        }),
        blocking: Box::new(apart::wait),
        // SAFETY: hn-d3d11 passes on what a host function was called with.
        call: Box::new(|ctx, function, args| unsafe { apart::call_game(ctx, function, args) }),
    };
    let direct3d = keep(Direct3D::new(side, archive)?);
    direct3d.ask_for_step(apart::step)?;
    direct3d.take_shortcuts(game.shortcuts);
    if !o.strict {
        direct3d.leave_out(left_out::write);
    }
    if game.classic.is_some() {
        classic::clock(direct3d)?;
    }
    let s = &o.table.settings;
    let objects = direct3d.create(s.width, s.height, archive, presenter)?;
    (game.adapt)(&objects)?;
    Ok((direct3d, objects))
}

fn presenter(o: &Options) -> HostResult<&'static MetalPresenter> {
    let device = hn_metal::device().map_err(metal)?;
    let queue = device
        .newCommandQueue()
        .ok_or_else(|| HostError("no Metal queue for the screen".into()))?;
    let mut setup = ScreenSetup::new(queue);
    (setup.width, setup.height) = (o.table.settings.width, o.table.settings.height);
    (setup.mode, setup.hz) = (o.screen_mode, HZ);
    if let Some(request) = &o.request {
        // 0 is a screen that does not say. It must not keep anybody from playing.
        setup.hz = match live::display(request.output.screen).hz {
            0 => 60.0,
            hz => hz as f64,
        };
    }
    if o.log.is_some() {
        setup.log_room = 1 << 18;
    }
    Ok(keep(if o.window {
        MetalPresenter::on_screen(setup)?
    } else {
        let mut album = Album::new(o.frames.clone(), o.shots.clone())?;
        MetalPresenter::off_screen(setup, move |picture| {
            if let Err(e) = album.see(picture) {
                loud_stop(&format!("a picture could not be kept: {e}"));
            }
        })?
    }))
}

/// Starts the engine and then opens the window. The caller opens the curtain when the page that lies over the game while it
/// loads is there too.
///
/// `wait` comes between the two: it gives what the window needs, when somebody plays.
fn meanwhile<F, W>(
    presenter: &MetalPresenter,
    begun: impl Fn() -> bool + Send + 'static,
    start: impl FnOnce() -> HostResult<()>,
    wait: impl FnOnce() -> HostResult<F>,
    open: impl FnOnce(&F) -> HostResult<W>,
    called_off: impl Fn(&F) -> bool,
) -> HostResult<(F, W)> {
    // Without a window every picture is looked at.
    if presenter.layer().is_some() {
        presenter.close_curtain(begun);
        // Nor is anything heard while a question of macOS lies over the window.
        hn_audio::set_user_volume(0.0);
    }
    start()?;
    // From here on the engine's threads are there, and must not see `exit`. Nothing has been played.
    let failed = |e: HostError| -> ! {
        let _ = writeln!(std::io::stderr(), "stopped: {e}");
        stop(1, "there is no window for the match")
    };
    let front = wait().unwrap_or_else(|e| failed(e));
    match open(&front) {
        Ok(window) => Ok((front, window)),
        Err(_) if called_off(&front) => stop(0, "called off before the window was there"),
        Err(e) => failed(e),
    }
}

/// What a match has in front of its players, but for the window.
struct Front {
    screen: Option<Screen>,
    pause: Option<Pause>,
    /// For the end of the Mac's session, once there is something to save.
    last: Rc<OnceCell<Rc<Saves>>>,
    quit: Quit,
    /// The screen stays on while the players only touch controllers.
    _awake: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}
impl Front {
    fn new(o: &Options, screen: Option<Screen>) -> HostResult<Self> {
        let request = o.request.as_ref().filter(|_| o.window);
        let pause = request.map(|r| Pause::new(&o.folders, r)).transpose()?;
        // Before there is something in the Dock. When the Mac is shut down the engine's threads must not see `exit`, and
        // the match's own loop gets no other turn, so it ends right here. Until the match runs there is nothing to save.
        let last: Rc<OnceCell<Rc<Saves>>> = Rc::default();
        let quit = match request {
            Some(_) => {
                let last = last.clone();
                Quit::listen(move || {
                    if let Some(saves) = last.get() {
                        saves.end_now();
                    }
                    stop(0, LOGS_OUT)
                })?
            }
            None => Quit::default(),
        };
        let awake = o.window.then(|| {
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated
                    | NSActivityOptions::IdleDisplaySleepDisabled
                    | NSActivityOptions::LatencyCritical,
                ns_string!("a match is on the screen"),
            )
        });
        Ok(Self {
            screen,
            pause,
            last,
            quit,
            _awake: awake,
        })
    }
}

/// `hn-app play`. Comes back only with an error; a match that ended well ends the program.
pub fn play(o: &Options) -> HostResult<()> {
    if !o.window && !o.mute {
        return Err(HostError(
            "a match without a window has to be silent: add --mute".into(),
        ));
    }
    let script = match &o.input {
        Some(file) => Some(
            String::from_utf8_lossy(&read(file)?)
                .parse::<Script>()
                .map_err(|e| HostError(e.to_string()))?,
        ),
        None => None,
    };
    if o.give_way && live::untouched_for() < ALONE {
        return Err(HostError(format!(
            "somebody used this Mac {:.0} s ago",
            live::untouched_for()
        )));
    }
    // From the lobby: until its window is there.
    let from_lobby = o.window && o.request.is_some();
    let in_front = (from_lobby && !o.ahead).then(InFront::begin);
    // One that is loaded ahead hears later which screen it goes to.
    let screen = (o.window && !o.ahead).then(|| screen_of(o)).transpose()?;
    let mut o = o.clone();
    if let (Some(screen), None) = (&screen, &o.request) {
        let settings = &mut o.table.settings;
        (settings.width, settings.height) = (screen.width, screen.height);
    }
    let o = &o;
    // Makes the private folder where there is none yet, or refuses it. The files in it are looked for after that.
    Folders::open(&o.folders.private, &o.folders.game)?;
    let began = Instant::now();
    pipelines::wake_metal();
    let game = games::by_id(&o.engine)?;
    let waiting = o
        .ahead
        .then(|| ahead::Waiting::begin(o, game.rules.folder))
        .transpose()?;
    let extra = extra(o, waiting.as_ref())?;
    let loaded = load(o, waiting.as_ref())?;
    note(&format!(
        "engine loaded, {} ms",
        began.elapsed().as_millis()
    ));

    let folder = pipelines::folder(o, game);
    let source = read(&folder.join(game.texts))?;
    let texts = TextShaders::read(&source).map_err(metal)?;
    let archive = pipelines::open(o, game, began)?;
    note(&format!(
        "{} pipelines listed, {} ms",
        archive.listed_count(),
        began.elapsed().as_millis()
    ));
    let there: &'static AtomicBool = keep(AtomicBool::new(false));
    archive.when_there(|| there.store(true, Release));
    // Before the wait: what brings the pictures to the screen makes the driver compile too.
    let presenter = presenter(o)?;
    // The menu has done this already, unless macOS has cleared it away since.
    let mut done = match o.request.is_some() && is_warm(o, game)? {
        true => 0,
        false => {
            pipelines::wait_for(archive);
            (game.warm)(archive, &folder)?
        }
    };
    if o.request.is_none() || done > 0 {
        done += every_copy()?;
        settle::wait();
    }
    note(&format!(
        "warm-up: {done} operations, {} ms, over at {}",
        began.elapsed().as_millis(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |t| t.as_millis())
    ));

    // Before the window, which would be black until this is ready.
    let front = match waiting {
        Some(_) => None,
        None => Some(Front::new(o, screen)?),
    };
    // A script plays alone. In a match from the menu everybody holds a controller: a hand on the trackpad, or a cat on the
    // keyboard, must not move player 1.
    let hears = match o.request {
        Some(_) => hn_input::Options {
            keyboard_player: None,
            background: false,
        },
        None => Default::default(),
    };
    let pause_script = o
        .pause_script
        .as_deref()
        .map(|path| live::PadScript::load(path, true))
        .transpose()
        .map_err(HostError)?;
    let by_hand = o.window && script.is_none() && pause_script.is_none();
    // The checks look for this line: it says which of the two this match is.
    note(match o.strict {
        true => "strict: a missing piece of the picture ends the match",
        false => "a missing piece of the picture is left out",
    });
    if !o.strict {
        left_out::begin(o);
    }
    let options = o.clone();
    let (direct3d, objects) = on_game_thread(&TURNS, move |_| {
        shader_compiler::install(texts)?;
        if game.classic.is_some() {
            classic::before_graphics(&options, &source, game.id == "halo1")?;
        }
        graphics(game, &options, archive, presenter)
    })??;
    start_code(game)?;
    note(&format!(
        "the engine's own start-up code has run, {} ms",
        began.elapsed().as_millis()
    ));

    let input = loaded.input.clone();
    let players = o.request.as_ref().map(|r| &r.players[..]);
    if pause_script.is_some() {
        // Publish neutral pads before engine startup so >8 s loads never trip `Reseat` / missing-controller pause.
        if let Some(players) = players {
            for seat in players {
                input.publish(usize::from(seat.controller), Some(PadState::default()));
            }
        } else {
            for seat in 0..(o.start.players as usize).min(hn_input::PLAYERS) {
                input.publish(seat, Some(PadState::default()));
            }
        }
    }
    let seats = players.map(live::Seats::new);
    let mine = |s: &hn_menu::SeatRequest| {
        let holder = hn_menu::Holder {
            name: s.name.clone(),
            twin: s.twin,
            ids: s.ids.clone(),
            kind: s.kind,
        };
        (s.controller.into(), holder)
    };
    let pads: &Pads = keep(Pads::new(
        loaded.input,
        script,
        o.start.players,
        seats.clone(),
    ));
    let parts = Parts {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
        graphics: direct3d,
        input: pads,
        large_groups: true,
    };
    let mcc = Mcc::new(
        parts,
        game.rules,
        loaded.engine,
        loaded.folders,
        o.folders.fonts.clone(),
    );
    let mcc = match game.classic {
        Some(launcher) => mcc.with_classic(launcher),
        None => mcc,
    };
    let mut table = o.table.clone();
    if o.request.is_some() {
        // Keep engine output at full level so `hn_audio::set_user_volume` is the sole volume control.
        table.settings.volume = Some(100);
    }
    mcc.set_table(table);
    mcc.set_extra(extra);
    // The engine loads while the window opens. Until the window is there none of its
    // pictures goes to the screen, and once it plays it waits for that, so nobody misses the beginning.
    let mcc: &'static Mcc = keep(mcc);
    let start = || mcc.start(&o.start, objects);
    let begun = || mcc.state() == MatchState::Playing;
    let pressed = OnceCell::new();
    // Somebody plays: with the options as they are by then.
    let wait = || -> HostResult<(Options, Front, Option<InFront>)> {
        let Some(waiting) = waiting else {
            let front = front.ok_or_else(|| HostError("nothing to show".into()))?;
            return Ok((o.clone(), front, in_front));
        };
        let has_ended = || match mcc.state() {
            MatchState::Ended { reason, message } => Some(format!("{reason} {message}")),
            _ => None,
        };
        let o = waiting.wait(o, || there.load(Acquire), has_ended);
        let _ = pressed.set(Instant::now());
        let in_front = from_lobby.then(InFront::begin);
        // The engine goes on at once, or as soon as it is that far. Its first picture waits for the window.
        hn_mcc::ahead::open();
        if let (Some(seats), Some(request)) = (&seats, &o.request) {
            seats.sit_down(&request.players);
        }
        onscreen::hear(&o);
        let screen = o.window.then(|| screen_of(&o)).transpose()?;
        let front = Front::new(&o, screen)?;
        Ok((o, front, in_front))
    };
    let open = |(o, front, _): &(Options, Front, Option<InFront>)| {
        let screen = front.screen.as_ref();
        screen.map(|s| open_window(o, s, presenter)).transpose()
    };
    let called_off = |(o, front, _): &(Options, Front, Option<InFront>)| {
        front.quit.is_asked() || is_menu_gone(o)
    };
    let ((o, front, in_front), window) =
        meanwhile(presenter, begun, start, wait, open, called_off)?;
    let o = &o;
    let Front {
        screen,
        mut pause,
        last,
        quit,
        _awake,
    } = front;
    let over = window.as_ref().is_some_and(GameWindow::is_over_the_lobby);
    // One that has come over the lobby is not in front yet.
    let in_front = in_front.filter(|_| over);
    let players = o.request.as_ref().map(|r| &r.players[..]);
    let places = Places::open(&o.folders.private, &o.folders.game).map_err(HostError)?;
    let checkpoints = Checkpoints::new(
        places.clone(),
        format!("{}-{}", game.id, o.start.map),
        o.request.as_ref().and_then(Progress::of),
        saved_game(o),
    );
    if let Some(pause) = &mut pause {
        match over {
            true => pause.load_under_the_lobby(),
            false => pause.load(),
        }
    }
    let native = by_hand.then(|| Native::start(input.clone(), hears));
    if o.window && !over {
        // The menu hides itself when it reads this. Our window shows the same loading page by now.
        println!("{SHOWN}");
    }
    // Now that the controllers are looked for.
    let reseat = live::Reseat::new(
        players.unwrap_or_default().iter().map(mine),
        Duration::from_secs(8),
    );
    hn_audio::set_user_volume(gain(o));
    // No picture is shown before everything is there that it could ask for.
    archive.when_there(|| presenter.open_curtain());
    note(&format!(
        "the engine loads, and its window is there, {} ms",
        began.elapsed().as_millis()
    ));
    if let Some(pressed) = pressed.get() {
        note(&format!(
            "that is {} ms after Play",
            pressed.elapsed().as_millis()
        ));
    }

    let saves = Rc::new(Saves::new(
        mcc,
        input.clone(),
        o.film.is_some(),
        checkpoints,
    ));
    let _ = last.set(saves.clone());
    last_words::listen();
    let mut table = Match {
        o,
        game,
        places,
        saves,
        told_unsaved: false,
        direct3d,
        blind: Blind::default(),
        mcc,
        window: window.as_ref(),
        screens: Watch::new(),
        pads,
        seats,
        input: &input,
        native,
        back: false,
        handed_over: false,
        farewell: Farewell::default(),
        reseat,
        in_match: false,
        pause,
        pause_script,
        tally: Tally::default(),
        restart: false,
        menu_since: None,
        completed: false,
        over_now: false,
        itself: false,
        shown_at: None,
        presenter,
        over,
        unveil: Unveil::default(),
        in_front,
        finishes: None,
        glass_told: false,
        missed: false,
        quit,
    };
    let message = table.watch(began);
    if message.is_ok() {
        table.give_the_screen_back(began);
    }
    // Also after a mistake: the lobby gives everybody their own controller again.
    table.leave();
    let message = message?;
    let (itself, handed_over) = (table.itself, table.handed_over);
    let goes_unseen = table.farewell.is_over();
    if let Some(native) = &table.native {
        native.set_in_match(false);
    }
    let (tally, restart) = (std::mem::take(&mut table.tally), table.restart);
    drop(table);
    apart::finish_notes();
    direct3d.finish();
    let counts = presenter.counts();
    let turns = loaded.audio.take_turn_report();
    let heard: Vec<_> = hn_audio::report::heard()
        .iter()
        .map(ToString::to_string)
        .collect();
    let broken = hn_audio::report::NOT_NUMBERS.load(std::sync::atomic::Ordering::Relaxed);
    if broken > 0 {
        println!("sound: an effect of the game gave no numbers {broken} times");
    }
    println!(
        "played {} steps, {} pictures in {:.1} s; {message}; graphics errors {}; sound {turns:?}; heard {}",
        tally.steps(),
        mcc.frames(),
        began.elapsed().as_secs_f64(),
        counts.gpu_errors,
        heard.join(" + "),
    );
    if itself {
        return Err(HostError(message));
    }
    use std::sync::atomic::Ordering::Relaxed;
    let spared = &hn_d3d11::SPARED;
    let refused = [
        ("stamp_query", spared.stamp_query_active.load(Relaxed)),
        (
            "stamp_no_clear",
            spared.stamp_no_clear_waiting.load(Relaxed),
        ),
        ("stamp_screen", spared.stamp_partial_screen.load(Relaxed)),
        ("stamp_state", spared.stamp_state_mismatch.load(Relaxed)),
        ("stamp_const", spared.stamp_const_mismatch.load(Relaxed)),
        ("stamp_clear", spared.stamp_no_matching_clear.load(Relaxed)),
        ("wait_batch", spared.wait_bad_batch.load(Relaxed)),
        ("wait_range", spared.wait_bad_range.load(Relaxed)),
        ("wait_chain", spared.wait_broken_chain.load(Relaxed)),
    ];
    let reasons: Vec<_> = refused
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name}={n}"))
        .collect();
    if reasons.is_empty() {
        println!(
            "left out unseen: {} stamps, {} waits, {} blurs",
            spared.stamps.load(Relaxed),
            spared.waits.load(Relaxed),
            spared.blurs.load(Relaxed),
        );
    } else {
        println!(
            "left out unseen: {} stamps, {} waits, {} blurs (refused: {})",
            spared.stamps.load(Relaxed),
            spared.waits.load(Relaxed),
            spared.blurs.load(Relaxed),
            reasons.join(", "),
        );
    }
    match game.steps {
        Steps::Engine(_) => println!("pace: {tally}"),
        Steps::Clock => println!("pace: {tally} (steps by the clock on the wall, not counted)"),
    }
    if let Some(file) = &o.log {
        let entries = presenter.log().take_all();
        let meta = [
            ("mode".into(), o.screen_mode.to_string()),
            ("hz".into(), format!("{HZ}")),
            (
                "screen".into(),
                screen.map_or_else(|| "none".into(), |s| s.about),
            ),
            (
                "picture".into(),
                format!("{}x{}", o.table.settings.width, o.table.settings.height),
            ),
            ("map".into(), o.start.map.to_string()),
            ("players".into(), o.start.players.to_string()),
            ("counts".into(), format!("{counts:?}")),
        ];
        let mut out = vec![];
        write_csv(&mut out, &meta, &entries, Columns::All)
            .and_then(|()| std::fs::write(file, out))
            .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    }
    match window {
        // Nobody sees it any more, and the lobby is in front of it: nothing that asks for the front.
        Some(window) if handed_over || goes_unseen => std::mem::forget(window),
        Some(window) => window.close(),
        None => {}
    }
    // Engine threads may still be there, so nothing is taken apart.
    match restart {
        true => stop(RESTART, "the same match again"),
        false => stop(0, "the match is over"),
    }
}

/// The lobby was ended by force. Nobody reads what this program says any more.
pub fn is_menu_gone(o: &Options) -> bool {
    let gone = o.request.is_some() && helpers::is_orphan();
    if gone {
        helpers::say_to_nobody();
    }
    gone
}

/// A folder of our own in the private folder, made if it is not there. A link in its place that leads out is refused:
/// what is written there would land among somebody else's files.
fn own_folder(folders: &Folders, name: &str) -> HostResult<PathBuf> {
    let folder = folders.on_this_mac(&format!("{}{name}", hn_mcc::DRIVE))?;
    let made = std::fs::create_dir_all(&folder);
    made.map_err(|e| HostError(format!("{}: {e}", folder.display())))?;
    Ok(folder)
}

/// The folder for what the game keeps about its sound, which it names `windows`. The same rule holds for it as for the
/// private folder it lies in: no `..`, and no link leads out. The folder itself is checked before it is made.
fn sound_settings(folders: &Folders, windows: String) -> HostResult<MappedFolder> {
    let ours = format!(r"{}Sound settings\", hn_mcc::DRIVE);
    let root = folders.on_this_mac(&ours)?;
    std::fs::create_dir_all(&root).map_err(|e| HostError(format!("{}: {e}", root.display())))?;
    let (folders, start) = (folders.clone(), windows.len());
    Ok(MappedFolder {
        windows,
        root,
        on_this_mac: Box::new(move |path| {
            // The folder itself comes without the backslash at the end.
            let below = path.get(start..).unwrap_or_default();
            folders.on_this_mac(&format!("{ours}{below}"))
        }),
    })
}

/// A file of the private folder: its real path, and what that is below the folder. It has to be the file itself. Neither
/// `..` nor a link leads out of the folder, and none leads to another file in it either, as in hn-menu's `check_files`.
fn inside(private: &Path, file: &Path) -> HostResult<(PathBuf, PathBuf)> {
    let refused = |why: &str| HostError(format!("{} {why}", file.display()));
    let outside = || refused("is not in the private folder");
    let private = private.canonicalize().map_err(|_| outside())?;
    let named = std::path::absolute(file).map_err(|_| outside())?;
    // From the file up to the folder. What the folder itself lies behind does not matter.
    for part in named.ancestors() {
        // A link in the folder that leads back to it is one like any other.
        let within = |p: &Path| {
            p.canonicalize()
                .is_ok_and(|real| real.starts_with(&private))
        };
        let round = part.is_symlink() && part.parent().is_some_and(within);
        if part != named && !round && part.canonicalize().is_ok_and(|real| real == private) {
            let real = file.canonicalize().map_err(|_| outside())?;
            let below = real.strip_prefix(&private).map_err(|_| outside())?;
            return Ok((real.clone(), below.to_path_buf()));
        }
        if part.is_symlink() {
            return Err(refused("is a link, or behind one"));
        }
    }
    Err(outside())
}

/// The saved game this match goes on from.
fn saved_game(o: &Options) -> Option<&Path> {
    let asked = o.request.as_ref().and_then(|r| r.resume.as_ref());
    o.resume.as_ref().or(asked).map(PathBuf::as_path)
}

/// Skulls, a saved game and a film, read and checked before anything starts. `_waiting`: a match that is loaded ahead has
/// written down by then which files these are, so that one that is replaced while it is read counts as changed.
pub fn extra(o: &Options, _waiting: Option<&ahead::Waiting>) -> HostResult<Extra> {
    let film = match &o.film {
        Some(file) => {
            let below = inside(&o.folders.private, file)?.1;
            let below = below.to_string_lossy().replace('/', "\\");
            Some(format!("{}{below}", hn_mcc::DRIVE))
        }
        None => None,
    };
    // The menu names one of its own. Whoever starts a match with words may take any.
    let saved_game = match saved_game(o) {
        Some(file) if o.resume.is_some() => Some(read(file)?),
        Some(file) => Some(read(&inside(&o.folders.private, file)?.0)?),
        None => None,
    };
    Ok(Extra {
        skulls: o.skulls,
        saved_game,
        film,
    })
}

/// On the players' menu, once.
const NO_PICTURE: &str =
    "Halo can’t show the picture here. You can resume, or return to the lobby.";
const NOT_SAVED: &str =
    "The last checkpoint could not be saved. Your Mac may be out of space. You can play on.";

/// The game draws, but nothing of it is seen, because a piece was left out. The players are asked once each time.
#[derive(Default)]
struct Blind {
    asked: bool,
    /// The menu opens for this now.
    opens: bool,
}
impl Blind {
    /// Does the menu have to open?
    fn asks(&mut self, blind: bool, can_ask: bool) -> bool {
        self.asked &= blind;
        self.opens = blind && can_ask && !self.asked;
        self.asked |= self.opens;
        self.opens
    }
    fn is_reason(&self) -> bool {
        self.opens
    }
}

/// A running match, as the main thread sees it.
struct Match<'a> {
    o: &'a Options,
    game: &'static Game,
    mcc: &'a Mcc,
    places: Places,
    saves: Rc<Saves>,
    /// The players were told that a checkpoint could not be written.
    told_unsaved: bool,
    direct3d: &'static Direct3D,
    blind: Blind,
    window: Option<&'a GameWindow>,
    screens: Watch,
    pads: &'a Pads,
    /// The same as in `pads`.
    seats: Option<live::Seats>,
    input: &'a Input,
    /// `None` when a script plays, or without a window, and once the lobby has the controllers again.
    native: Option<Native>,
    /// The players go back to the lobby, and whether it has been told that it may come.
    back: bool,
    handed_over: bool,
    farewell: Farewell,
    reseat: live::Reseat,
    /// What hn-input was told last.
    in_match: bool,
    pause: Option<Pause>,
    pause_script: Option<live::PadScript>,
    tally: Tally,
    restart: bool,
    /// For `--menu-at`: when the menu was opened.
    menu_since: Option<Instant>,
    /// The game ended the match itself.
    completed: bool,
    /// For `--over-at`: the match counts as one that ended by itself.
    over_now: bool,
    /// The same in a match without a lobby: still no good end, but the last lines tell what was drawn and heard.
    itself: bool,
    /// How many pictures there were when play began, until the loading page is taken away.
    shown_at: Option<u64>,
    presenter: &'static MetalPresenter,
    /// The lobby's page is under the window until the game has a picture on the screen.
    over: bool,
    unveil: Unveil,
    /// Until macOS has given it the front.
    in_front: Option<InFront>,
    /// From the moment it was told to end until it has.
    finishes: Option<InFront>,
    /// The log has the time of the first picture on the glass.
    glass_told: bool,
    /// Whoever's controller did not come with the match has been asked for.
    missed: bool,
    /// "Quit" in the Dock.
    quit: Quit,
}

impl Match<'_> {
    /// Waits for the end of the match, or asks for it. Says why it ended.
    fn watch(&mut self, began: Instant) -> HostResult<String> {
        let (o, mcc) = (self.o, self.mcc);
        let mut playing: Option<Instant> = None;
        let mut leaving: Option<(Instant, &str)> = None;
        let mut told = began;
        let (mut forge, mut checkpoint) = (o.save_forge_at, o.checkpoint_at);
        let mut played = Played::default();
        loop {
            match self.window {
                Some(_) => live::events(0.008),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
            if last_words::is_told() {
                self.saves.end_now();
                stop(0, LOGS_OUT);
            }
            match mcc.state() {
                MatchState::Ended { reason, message } => {
                    // It may have handed something over since the last look.
                    self.keep_saves();
                    self.completed |= self.over_now;
                    return match leaving {
                        Some((_, why)) => Ok(why.into()),
                        // The end of a mission, or of a match with a limit.
                        None if o.request.is_some() && reason == 0 => {
                            self.completed = true;
                            Ok("it is over".into())
                        }
                        None => {
                            let why =
                                format!("the match ended by itself, reason {reason} {message}");
                            self.itself = reason == 0;
                            if self.itself {
                                Ok(why)
                            } else {
                                Err(HostError(why))
                            }
                        }
                    };
                }
                MatchState::Playing if playing.is_none() => {
                    note(&format!("playing, {} ms", began.elapsed().as_millis()));
                    playing = Some(Instant::now());
                    self.shown_at = Some(mcc.frames());
                }
                _ => {}
            }
            self.show_game();
            if let (Some(since), Steps::Clock) = (playing, self.game.steps) {
                steps::set_played(since.elapsed());
            }
            let plays = playing.is_some() && leaving.is_none();
            let turn = played.look(Instant::now(), plays);
            if plays {
                self.tally.see(steps::finished(), mcc.frames());
                if !self.pause.as_ref().is_some_and(Pause::is_open) {
                    self.saves.played.set(self.saves.played.get() + turn);
                }
            }
            if told.elapsed() > Duration::from_secs(5) {
                told = Instant::now();
                note(&format!(
                    "{:.0} s: {:?}, step {}, {} pictures",
                    began.elapsed().as_secs_f64(),
                    mcc.state(),
                    steps::finished(),
                    mcc.frames()
                ));
            }
            self.keep_saves();
            self.controllers();
            if leaving.is_none() {
                self.screens.look(self.window, self.pause.as_ref());
            }
            if self.handed_over {
                // The lobby may have been ended by force.
                is_menu_gone(self.o);
                let now = began.elapsed().as_secs_f64();
                if self.farewell.look(live::is_other_in_front, now) {
                    self.go_away();
                }
            }
            if let Some((since, _)) = leaving {
                // While it loads the engine may not listen. Nothing has been played, so nothing is lost.
                if playing.is_none() && since.elapsed() > Duration::from_secs(3) {
                    self.leave();
                    stop(
                        if self.restart { RESTART } else { 0 },
                        "stopped while it loaded",
                    );
                }
                // A map that is being saved has 7.5 s, and the slowest engine 20.8 s after that.
                if since.elapsed() > LEAVING {
                    return Err(HostError("the match does not end".into()));
                }
                if let Some(pause) = self.pause.as_mut().filter(|_| !self.handed_over) {
                    pause.tick(self.native.as_ref(), self.input);
                }
                continue;
            }
            if forge > 0 && steps::finished() >= forge {
                forge = 0;
                if mcc.save_layout().is_none() {
                    return Err(HostError("this match has no Forge map to save".into()));
                }
            }
            if checkpoint > 0 && playing.is_some() && steps::finished() >= checkpoint {
                note(&format!("a checkpoint at step {}", steps::finished()));
                checkpoint = 0;
                mcc.make_checkpoint();
            }
            let long = playing.is_some_and(|p| {
                o.seconds > 0 && p.elapsed() > Duration::from_secs(u64::from(o.seconds))
            });
            if self.quit.takes_next_screen()
                && let Some(window) = self.window
            {
                window.go_on();
            }
            let why = if let Some(why) = self.menu() {
                why
            } else if o.give_way && live::untouched_for() < began.elapsed().as_secs_f64() {
                "somebody is using the Mac"
            } else if o.end_tick > 0 && steps::finished() >= o.end_tick {
                "the last step asked for"
            } else if self.is_over_for_a_check() {
                self.over_now = true;
                "it is over"
            } else if long {
                "the time asked for"
            } else if is_menu_gone(self.o) {
                "the menu is gone"
            } else if self.quit.is_asked() {
                "somebody quit"
            } else {
                continue;
            };
            leaving = Some((Instant::now(), why));
            self.end_unseen();
            mcc.request_exit();
            if self.back {
                self.hand_over();
            }
        }
    }

    /// The engine still has to finish: a film, a mission's last checkpoint. Nobody wants to see that, and the next match
    /// waits for it. So the last picture stays as it is, nothing is heard, and the engine takes its steps faster.
    ///
    /// Without its window macOS counts the match among the background apps: 26 steps a second. Halo 3 was given up then
    /// before its film was finished.
    fn end_unseen(&mut self) {
        if self.o.request.is_none() {
            return;
        }
        self.finishes = Some(InFront::begin());
        hn_audio::set_user_volume(0.0);
        self.presenter.close_curtain(|| false);
        hn_mcc::frame_time::hurry();
    }

    fn is_over_for_a_check(&self) -> bool {
        let at = self.o.over_at.filter(|at| at.0 == self.o.script_epoch);
        at.is_some_and(|at| steps::finished() >= at.1)
    }

    /// The match is over by itself, or its players start it again: the lobby comes over the last picture, as after "Return
    /// to lobby", and the window goes behind it. Everything is saved by
    /// now, for the engine has ended.
    fn give_the_screen_back(&mut self, began: Instant) {
        if self.handed_over || self.window.is_none() || self.o.request.is_none() {
            return;
        }
        if self.pause_script.is_some() {
            println!("[app] over at {}", live::unix_ms());
        }
        if self.completed {
            self.hand_over();
        } else if self.restart {
            // The controllers stay here until the program ends: the lobby does not need them for its loading page.
            hn_audio::set_user_volume(0.0);
            live::give_way_to_parent();
            println!("{AGAIN}");
        } else {
            return;
        }
        // Whoever plays another game meanwhile keeps that in front, and the lobby comes behind it.
        let until = Instant::now() + COMES;
        while Instant::now() < until && !is_menu_gone(self.o) {
            live::events(0.008);
            let now = began.elapsed().as_secs_f64();
            if self.farewell.look(live::is_other_in_front, now) {
                self.go_away();
                return;
            }
        }
    }

    /// The lobby may have the screen and the controllers now. The engine still writes its last checkpoint, film or Forge
    /// map: that goes on here, unseen and unheard.
    fn hand_over(&mut self) {
        hn_audio::set_user_volume(0.0);
        self.leave();
        // Only one program can hold a controller. This one has let go of all of them when the next line has run.
        self.native = None;
        self.handed_over = true;
        live::give_way_to_parent();
        println!("{HANDED_OVER}");
    }

    /// Nothing of this match can be seen or chosen any more, while its engine writes what is left.
    fn go_away(&mut self) {
        if let Some(pause) = &mut self.pause {
            pause.put_away();
        }
        if let Some(window) = self.window {
            window.vanish();
        }
        live::leave_the_dock();
    }

    /// The loading page goes when the game has a picture of its own to show. Then whoever has no controller is asked for.
    fn show_game(&mut self) {
        let shown = self.presenter.first_shown();
        if let Some(at) = shown.filter(|_| !self.glass_told) {
            self.glass_told = true;
            let ago = ((hn_present::now() - at) * 1e3) as u128;
            println!(
                "[app] on the glass at {}",
                live::unix_ms().saturating_sub(ago)
            );
        }
        if self.window.is_none_or(GameWindow::has_risen) {
            self.in_front = None;
        }
        let Some(pause) = &mut self.pause else { return };
        let mut drawn = self.shown_at.is_some_and(|n| self.mcc.frames() > n + 1);
        if self.over {
            let now = hn_present::now();
            drawn =
                self.shown_at.is_some() && self.unveil.look(shown.is_some() && drawn, drawn, now);
            if let Some(window) = self.window.filter(|_| drawn) {
                window.unveil();
                // The lobby hides itself when it reads this.
                println!("{SHOWN}");
            }
        }
        if drawn {
            self.shown_at = None;
            pause.loaded();
            if let Some(script) = &mut self.pause_script {
                println!("[app] first game frame at {}", live::unix_ms());
                script.begin(self.o.script_epoch, self.input);
            }
        }
        if !self.missed && !pause.is_loading() && self.reseat.is_done() {
            self.missed = true;
            pause.miss();
        }
    }

    /// For the lobby: who holds what now, and whether the mission was finished.
    fn leave(&mut self) {
        // It was told already, and the note may be the next match's by now.
        if self.handed_over {
            return;
        }
        // The match was played. Without this the lobby only asks for a button once more.
        if let Err(e) = self.try_leave() {
            note(&format!("nothing left for the lobby: {e}"));
        }
    }
    fn try_leave(&mut self) -> HostResult<()> {
        let (Some(request), Some(pause)) = (&self.o.request, &self.pause) else {
            return Ok(());
        };
        let ended = Ended {
            seats: pause.holders(),
            completed: self.completed && matches!(request.mode, Some(1 | 2)),
        };
        self.places.leave(&ended).map_err(HostError)?;
        if self.completed {
            self.saves.finish().map_err(HostError)?;
        }
        Ok(())
    }

    /// Everybody gets their own controller, and hn-input hears when nobody is missed and the match runs: then it stops
    /// looking for more.
    fn controllers(&mut self) {
        let Some(native) = &self.native else { return };
        self.reseat.tick(native, false);
        let quiet = |p: &Pause| p.is_complete() && !p.is_open();
        let on = self.reseat.is_done() && self.pause.as_ref().is_none_or(quiet);
        if on != self.in_match {
            self.in_match = on;
            native.set_in_match(on);
        }
        let complete = self.pause.as_ref().is_none_or(Pause::is_complete);
        native.set_awaited(!self.reseat.is_done() || !complete);
    }

    /// The players' menu. Gives the reason to leave, if they do.
    fn menu(&mut self) -> Option<&'static str> {
        let pressed = self.mcc.take_menu_press();
        let can_ask = (self.pause.as_ref()).is_none_or(|p| !p.is_loading() && !p.is_open());
        if self.blind.asks(self.direct3d.is_blind(), can_ask) {
            note("the players see no picture, because a piece of it is missing");
            if let Some(pause) = &mut self.pause {
                pause.stop_blind();
            }
        }
        let Some(pause) = &mut self.pause else {
            return (pressed && self.window.is_some())
                .then_some("a player pressed the menu button");
        };
        let at = self.o.menu_at;
        match self.menu_since {
            None if at > 0 && steps::finished() >= at => {
                self.menu_since = Some(Instant::now());
                pause.press_escape();
            }
            Some(since) if pause.is_open() && since.elapsed() > Duration::from_secs(4) => {
                pause.press_escape();
            }
            _ => {}
        }
        if pause.is_closed() {
            return Some("the match's window was closed");
        }
        if let Some(script) = &mut self.pause_script {
            script.tick(self.input);
        }
        let choice = pause.tick(self.native.as_ref(), self.input);
        if let (Some(styles), Some(seats)) = (pause.take_styles(), &self.seats) {
            for (player, style) in styles.into_iter().enumerate() {
                seats.set_style(player, style);
            }
        }
        if let Some(seats) = &self.seats {
            for (player, kind) in pause.take_kinds() {
                seats.set_kind(player, kind);
            }
        }
        match choice? {
            Choice::Open => {
                note(&format!("the menu is open, step {}", steps::finished()));
                self.mcc.set_paused(true);
                live::silence(self.input);
                if self.blind.is_reason() {
                    pause.tell(NO_PICTURE);
                } else if self.saves.unsaved.get()
                    && !std::mem::replace(&mut self.told_unsaved, true)
                {
                    pause.tell(NOT_SAVED);
                }
            }
            Choice::Resume => {
                note(&format!("the menu is closed, step {}", steps::finished()));
                self.pads.hand_over();
                self.mcc.set_paused(false);
            }
            Choice::SaveMap => {
                if self.mcc.save_layout().is_none() {
                    pause.saved("This map can’t be saved now.");
                }
            }
            Choice::Restart => {
                if self.pause_script.is_some() {
                    println!("[app] restart at {}", live::unix_ms());
                }
                self.restart = true;
                return Some("the players start again");
            }
            Choice::Leave => {
                if self.pause_script.is_some() {
                    println!("[app] return to lobby at {}", live::unix_ms());
                }
                self.back = true;
                return Some("the players go back to the menu");
            }
        }
        None
    }

    /// Checkpoints and Forge maps.
    fn keep_saves(&mut self) {
        self.saves.keep();
        if let Some((_, result)) = self.mcc.take_save_result() {
            note(&format!("Forge map: {result:?}"));
            if let Some(pause) = &self.pause {
                pause.saved(match result {
                    SaveResult::Saved(_) => "Map saved. You’ll find it in the lobby.",
                    _ => "The map was not saved.",
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn players_without_a_picture_are_asked_once_each_time() {
        let mut blind = Blind::default();
        assert!(!blind.asks(false, true));
        assert!(!blind.asks(true, false), "the menu is open, or it loads");
        assert!(blind.asks(true, true) && blind.is_reason());
        // They went on all the same.
        assert!(!blind.asks(true, false) && !blind.asks(true, true));
        assert!(!blind.is_reason(), "the next menu is their own");
        assert!(!blind.asks(false, true));
        assert!(blind.asks(true, true), "it was there in between");
    }

    #[test]
    fn the_engine_loads_while_the_window_opens() {
        let device = hn_metal::device().unwrap();
        let mut setup = ScreenSetup::new(device.newCommandQueue().unwrap());
        (setup.width, setup.height) = (64, 64);
        let presenter = MetalPresenter::on_screen(setup).unwrap();
        let loads = std::cell::Cell::new(false);
        let start = || {
            loads.set(true);
            assert_eq!(hn_audio::user_volume(), 0., "heard before it is seen");
            Ok(())
        };
        hn_audio::set_user_volume(1.);
        let open = |_: &()| Ok(loads.get());
        let window = meanwhile(&presenter, || false, start, || Ok(()), open, |_| false);
        assert!(window.unwrap().1, "the engine waited for the window");
    }

    #[test]
    fn a_saved_game_or_film_is_a_file_of_the_private_folder_itself() {
        let root = std::env::temp_dir().join(format!("hn-inside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let private = root.join("private");
        let saves = private.join("Saved games");
        fs::create_dir_all(&saves).unwrap();
        let file = saves.join("halo3-1.save");
        fs::write(&file, "x").unwrap();
        fs::write(root.join("elsewhere"), "x").unwrap();
        let below = Path::new("Saved games/halo3-1.save");
        let (real, found) = inside(&private, &file).unwrap();
        assert_eq!((real, &*found), (file.canonicalize().unwrap(), below));

        symlink(&file, saves.join("near")).unwrap();
        symlink(root.join("elsewhere"), saves.join("far")).unwrap();
        symlink(&saves, private.join("folder")).unwrap();
        symlink(&private, private.join("round")).unwrap();
        for bad in [
            saves.join("near"),
            saves.join("far"),
            private.join("folder/halo3-1.save"),
            private.join("round/Saved games/halo3-1.save"),
            private.join("../elsewhere"),
            saves.join("none"),
            private.clone(),
            root.join("elsewhere"),
            "/etc/hosts".into(),
        ] {
            assert!(inside(&private, &bad).is_err(), "{}", bad.display());
        }
        // The folder itself may lie behind a link, by whichever of its names the file is called.
        let other = root.join("other");
        symlink(&private, &other).unwrap();
        let by_other = other.join(below);
        for (folder, file) in [(&other, &by_other), (&private, &by_other), (&other, &file)] {
            assert_eq!(inside(folder, file).unwrap().1, below);
        }
        assert!(inside(&root.join("not there"), &file).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_of_our_own_is_no_link_that_leads_out() {
        let root = std::env::temp_dir().join(format!("hn-own-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["game", "outside"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let folders = Folders::open(&root.join("private"), &root.join("game")).unwrap();
        let there = folders.private().join("Windows");
        for target in ["outside", "outside/not there"] {
            symlink(root.join(target), &there).unwrap();
            assert!(own_folder(&folders, "Windows").is_err());
            fs::remove_file(&there).unwrap();
        }
        assert_eq!(fs::read_dir(root.join("outside")).unwrap().count(), 0);
        assert_eq!(own_folder(&folders, "Windows").unwrap(), there);
        assert!(there.is_dir());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_note_about_the_warm_up_writes_over_nothing_behind_a_link() {
        let root = std::env::temp_dir().join(format!("hn-warm-note-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("theirs")).unwrap();
        let theirs = root.join("theirs/halo3");
        fs::write(&theirs, "the player's").unwrap();
        // The folder is a link, then only the note in it.
        symlink(root.join("theirs"), root.join("Warmed up")).unwrap();
        let note = root.join("Warmed up/halo3");
        note_warm(&note, "warm").unwrap();
        assert_eq!(fs::read(&theirs).unwrap(), b"the player's");
        fs::remove_file(root.join("Warmed up")).unwrap();
        fs::create_dir(root.join("Warmed up")).unwrap();
        symlink(&theirs, &note).unwrap();
        note_warm(&note, "warm").unwrap();
        assert_eq!(fs::read(&theirs).unwrap(), b"the player's");
        assert_eq!(fs::read(&note).unwrap(), b"warm");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn one_game_without_its_files_does_not_lock_the_others() {
        let all = || ["halo3", "halo4", "haloreach"].map(|id| games::by_id(id).unwrap());
        let missing = |ids: &'static [&str]| {
            move |game: &Game| match ids.contains(&game.id) {
                true => Err(HostError(format!("{}.dll: No such file", game.id))),
                false => Ok(()),
            }
        };
        let (good, bad) = playable(all().into(), missing(&["halo4"])).unwrap();
        let good: Vec<_> = good.iter().map(|g| g.id).collect();
        assert_eq!(
            (good, bad),
            (vec!["halo3", "haloreach"], vec!["halo4".into()])
        );
        let none = playable(all().into(), missing(&["halo3", "halo4", "haloreach"]));
        assert_eq!(none.err().unwrap().0, "halo3.dll: No such file");
    }

    #[test]
    fn the_page_says_that_macos_may_be_asking_or_has_said_no() {
        use hn_menu::Prepare;
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("hn-asking-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let games = || vec![games::by_id("halo3").unwrap()];
        // Nobody can open the other end of this file yet, as behind a question of macOS.
        let file = root.join("engine.dll");
        let made = std::process::Command::new("mkfifo").arg(&file).status();
        assert!(made.unwrap().success());
        let reader = std::thread::spawn({
            let (root, file) = (root.clone(), file.clone());
            move || read_games(&root, games(), |_| hn_mcc::sha256_file(&file).map(drop)).is_ok()
        });
        let mut page = Prepare::new(0.);
        let asks = |page: &Prepare| page.detail(5.).contains("Check Mac for a popup");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!reader.is_finished() && asks(&page));
        fs::write(&file, "an engine").unwrap();
        assert!(reader.join().unwrap());
        page.take(Report::Read, 5.).unwrap();
        assert!(!asks(&page));

        let read = || {
            let none = |_: &Game| hn_mcc::sha256_file(&root.join("none.dll")).map(drop);
            read_games(&root, games(), none).err().unwrap().0
        };
        assert!(read().contains("No such file"), "{}", read());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
        let refused = read();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(refused, NOT_ALLOWED);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sound_settings_stay_in_the_private_folder() {
        let root = std::env::temp_dir().join(format!("hn-sound-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["game", "outside"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let folders = Folders::open(&root.join("private"), &root.join("game")).unwrap();
        let windows = r"C:\Halo\halo3\waves\Plug-In Settings\";
        let own = folders.private().join("Sound settings");

        // A link in the folder's own place is refused, and nothing is made behind it, also where it leads nowhere yet.
        for target in ["outside", "outside/not there"] {
            symlink(root.join(target), &own).unwrap();
            assert!(sound_settings(&folders, windows.into()).is_err());
            fs::remove_file(&own).unwrap();
        }
        assert_eq!(fs::read_dir(root.join("outside")).unwrap().count(), 0);

        let mapped = sound_settings(&folders, windows.into()).unwrap();
        assert_eq!((&*mapped.windows, &mapped.root), (windows, &own));
        assert!(own.is_dir());
        let place = |below: &str| (mapped.on_this_mac)(&format!("{windows}{below}"));
        let folder = (mapped.on_this_mac)(windows.trim_end_matches('\\'));
        assert_eq!(folder.unwrap(), own);
        // A file does not have to be there yet: the game makes them.
        assert_eq!(place(r"Waves\new.xps").unwrap(), own.join("Waves/new.xps"));

        for bad in [r"..\x", r"Waves\..\..\..\x", "../x", r".\x", "x:y"] {
            assert!(place(bad).is_err(), "{bad}");
        }
        symlink(root.join("outside"), own.join("link")).unwrap();
        symlink(root.join("outside/none"), own.join("nowhere")).unwrap();
        for bad in ["link", r"link\x.xps", "nowhere"] {
            assert!(place(bad).is_err(), "{bad}");
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
