//! Puts the parts together, in the order they need each other, and plays one match.
use crate::{
    TURNS, apart, classic,
    games::{self, Bind, Game, Steps},
    live,
    lobby::SHOWN,
    metal, note,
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
use hn_menu::{Ended, Places, Progress, Report};
use hn_metal::{archive::Archive, every_copy, gpu::Gpu};
use hn_present::{
    GameWindow, MetalPresenter, Screen, Setup as ScreenSetup,
    framelog::{Columns, write_csv},
};
use hn_shaders::texts::TextShaders;
use hn_win32::{MappedFolder, Setup, Windows};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};
use objc2_metal::MTLDevice;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::NonNull,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

/// The game's name for the folder of the collection, as in `C:\Halo`.
const NAME: &str = "Halo";
/// The screen a match in a window needs, unless the menu asked for it: that takes the screen as it is.
const HZ: f64 = 120.0;
/// The exit code that asks the menu for the same match again.
pub const RESTART: i32 = 80;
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

/// Windows, sound, controllers and the engine with its companions, up to where the engine's own code could run.
fn load(o: &Options) -> HostResult<Loaded> {
    let game = games::by_id(&o.engine)?;
    let images = game.images()?;
    let folders = Folders::open(&o.folders.private, &o.folders.game)?;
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
    let gain = if o.silent {
        0.0
    } else if o.request.is_some() {
        f32::from(o.volume) / 100.0
    } else if o.mute {
        0.0
    } else {
        1.0
    };
    hn_audio::set_user_volume(gain);
    let audio = XAudioHost::new(services).install(output)?;
    (game.sound)(services);

    let own = folders.clone();
    let own_folder = |name: &str| {
        let folder = folders.private().join(name);
        let made = std::fs::create_dir_all(&folder);
        made.map_err(|e| HostError(format!("{}: {e}", folder.display())))?;
        HostResult::Ok(folder)
    };
    let user_folder = own_folder("Windows")?;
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
    let loaded = load(o)?;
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

/// The warm-up of the game the options name, and nothing else. The driver keeps what it made.
pub fn warm(o: &Options) -> HostResult<()> {
    let game = games::by_id(&o.engine)?;
    let archive = pipelines::open(o, game)?;
    let done = (game.warm)(archive, &pipelines::folder(o, game))? + every_copy()?;
    settle::wait();
    note(&format!("{}: {done} operations", game.id));
    Ok(())
}

/// Did the menu's warm-up of this game leave everything in the driver's keeping?
fn is_warm(o: &Options, game: &Game) -> HostResult<bool> {
    let note = o.folders.private.join("Warmed up").join(game.id);
    let name = pipelines::name(o, game)?;
    Ok(settle::keeps_something() && std::fs::read_to_string(note).is_ok_and(|old| old == name))
}

/// The warm-up of every game in this program that this Mac's driver has not seen yet, each in a process of its own, so
/// that the memory comes back. One after the other: Metal gives processes that run side by side a file each for their
/// programs, and a match then finds only a part of them (work/reports/57). Gives how many there were to do.
fn warm_all(o: &Options, games: &[&'static Game]) -> HostResult<usize> {
    let failed = |e: std::io::Error| HostError(format!("the warm-up: {e}"));
    let notes = o.folders.private.join("Warmed up");
    std::fs::create_dir_all(&notes).map_err(failed)?;
    let kept = settle::keeps_something();
    let mut done = 0;
    for &game in games {
        let (note, name) = (notes.join(game.id), pipelines::name(o, game)?);
        if kept && std::fs::read_to_string(&note).is_ok_and(|old| old == name) {
            continue;
        }
        let mut one = Command::new(std::env::current_exe().map_err(failed)?);
        one.arg("warm").args(["--engine", game.id]);
        o.folders.words(&mut one);
        let status = one.stdout(Stdio::null()).status().map_err(failed)?;
        if !status.success() {
            return Err(HostError(format!("the warm-up of {}: {status}", game.id)));
        }
        std::fs::write(note, name).map_err(failed)?;
        done += 1;
    }
    Ok(done)
}

/// `hn-app get-ready`: what the menu waits for. The driver keeps what it made, so the matches find it there.
pub fn get_ready(o: &Options) -> HostResult<()> {
    let tell = |report: Report| println!("{}", report.to_line());
    let all = || -> HostResult<()> {
        let games: Vec<&Game> = games::ALL.iter().filter(|g| g.is_linked()).collect();
        if games.is_empty() {
            return Err(HostError("this build has no game in it".into()));
        }
        for game in &games {
            (game.verify)(&o.folders.game)?;
        }
        let o = &Options {
            report: true,
            ..o.clone()
        };
        pipelines::ensure(o, &games)?;
        tell(Report::WarmUp);
        let warmed = warm_all(o, &games)?;
        // What brings the pictures to the screen has a pipeline of its own, the same with and without a window.
        for window in [false, true] {
            presenter(&Options {
                window,
                ..o.clone()
            })?;
        }
        // On an ordinary start the driver has all of it already.
        if warmed > 0 {
            settle::wait();
        }
        Ok(())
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
    if o.request.is_some() {
        // 0 is a screen that does not say. It must not keep anybody from playing.
        setup.hz = match live::display().hz {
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
    let screen = o.window.then(|| screen(o)).transpose()?;
    let mut o = o.clone();
    if let (Some(screen), None) = (&screen, &o.request) {
        let settings = &mut o.table.settings;
        (settings.width, settings.height) = (screen.width, screen.height);
    }
    let o = &o;
    // Makes the private folder where there is none yet, or refuses it. The files in it are looked for after that.
    Folders::open(&o.folders.private, &o.folders.game)?;
    let extra = extra(o)?;
    let began = Instant::now();
    let game = games::by_id(&o.engine)?;
    let loaded = load(o)?;
    note(&format!(
        "engine loaded, {} ms",
        began.elapsed().as_millis()
    ));

    let folder = pipelines::folder(o, game);
    let source = read(&folder.join(game.texts))?;
    let texts = TextShaders::read(&source).map_err(metal)?;
    let archive = pipelines::open(o, game)?;
    note(&format!(
        "{} pipelines ready, 0 missing, {} ms",
        archive.entries().count(),
        began.elapsed().as_millis()
    ));
    // Before the wait: what brings the pictures to the screen makes the driver compile too.
    let presenter = presenter(o)?;
    // The menu has done this already, unless macOS has cleared it away since.
    let mut done = match o.request.is_some() && is_warm(o, game)? {
        true => 0,
        false => (game.warm)(archive, &folder)?,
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
    let request = o.request.as_ref().filter(|_| o.window);
    let mut pause = request.map(|r| Pause::new(&o.folders, r)).transpose()?;
    let window = screen
        .as_ref()
        .map(|screen| open_window(o, screen, presenter))
        .transpose()?;
    if let Some(pause) = &mut pause {
        pause.load();
    }
    // The screen stays on while the players only touch controllers.
    let _awake = o.window.then(|| {
        NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiated
                | NSActivityOptions::IdleDisplaySleepDisabled
                | NSActivityOptions::LatencyCritical,
            ns_string!("a match is on the screen"),
        )
    });
    // A script plays alone. In a match from the menu everybody holds a controller: a hand on the trackpad, or a cat on the
    // keyboard, must not move player 1.
    let options = match o.request {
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
    let native = (o.window && script.is_none() && pause_script.is_none())
        .then(|| Native::start(loaded.input.clone(), options));
    if o.window {
        // The menu hides itself when it reads this. Our window shows the same loading page by now.
        println!("{SHOWN}");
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
        };
        (s.controller.into(), holder)
    };
    let reseat = live::Reseat::new(
        players.unwrap_or_default().iter().map(mine),
        Duration::from_secs(8),
    );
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
    mcc.start(&o.start, objects)?;

    let mut table = Match {
        o,
        game,
        mcc: &mcc,
        window: window.as_ref(),
        pads,
        seats,
        input: &input,
        native: native.as_ref(),
        reseat,
        in_match: false,
        pause,
        pause_script,
        tally: Tally::default(),
        restart: false,
        menu_since: None,
        completed: false,
        shown_at: None,
        missed: false,
    };
    let message = table.watch(began);
    // Also after a mistake: the lobby gives everybody their own controller again.
    table.leave();
    let message = message?;
    let (tally, restart) = (std::mem::take(&mut table.tally), table.restart);
    drop(table);
    apart::finish_notes();
    direct3d.finish();
    let counts = presenter.counts();
    let turns = loaded.audio.take_turn_report();
    println!(
        "played {} steps, {} pictures in {:.1} s; {message}; graphics errors {}; sound {turns:?}",
        tally.steps(),
        mcc.frames(),
        began.elapsed().as_secs_f64(),
        counts.gpu_errors,
    );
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
    if let Some(native) = native {
        native.set_in_match(false);
    }
    if let Some(window) = window {
        window.close();
    }
    // Engine threads may still be there, so nothing is taken apart.
    match restart {
        true => stop(RESTART, "the same match again"),
        false => stop(0, "the match is over"),
    }
}

/// The screen a match goes to. The menu's matches take the main one as it is, and the layer fits their picture into
/// it. A match from words draws every dot of a screen of [`HZ`] itself.
fn screen(o: &Options) -> HostResult<Screen> {
    let main = main_thread()?;
    let s = &o.table.settings;
    let screen = if o.request.is_some() {
        Screen::main(main)?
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

fn open_window(o: &Options, screen: &Screen, presenter: &MetalPresenter) -> HostResult<GameWindow> {
    let layer = presenter
        .layer()
        .ok_or_else(|| HostError("the presenter has no layer".into()))?;
    let kind = match o.request {
        Some(_) => o.screen_mode,
        None => screen.covering(o.screen_mode),
    };
    let window = GameWindow::open(screen, &layer, kind, "Halo Native", || true)?;
    let (width, height) = window.pixels();
    let s = &o.table.settings;
    note(&format!(
        "window: {width} x {height} of macOS' dots, {}, the game draws {} x {}",
        if kind.space() {
            "a Space"
        } else {
            "borderless"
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

/// Skulls, a saved game and a film, read and checked before anything starts.
fn extra(o: &Options) -> HostResult<Extra> {
    let film = match &o.film {
        Some(file) => {
            let below = inside(&o.folders.private, file)?.1;
            let below = below.to_string_lossy().replace('/', "\\");
            Some(format!("{}{below}", hn_mcc::DRIVE))
        }
        None => None,
    };
    // The menu names one of its own. Whoever starts a match with words may take any.
    let asked = o.request.as_ref().and_then(|r| r.resume.as_ref());
    let saved_game = match (&o.resume, asked) {
        (Some(file), _) => Some(read(file)?),
        (None, Some(file)) => Some(read(&inside(&o.folders.private, file)?.0)?),
        (None, None) => None,
    };
    Ok(Extra {
        skulls: o.skulls,
        saved_game,
        film,
    })
}

/// A running match, as the main thread sees it.
struct Match<'a> {
    o: &'a Options,
    game: &'static Game,
    mcc: &'a Mcc,
    window: Option<&'a GameWindow>,
    pads: &'a Pads,
    /// The same as in `pads`.
    seats: Option<live::Seats>,
    input: &'a Input,
    /// `None` when a script plays, or without a window.
    native: Option<&'a Native>,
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
    /// How many pictures there were when play began, until the loading page is taken away.
    shown_at: Option<u64>,
    /// Whoever's controller did not come with the match has been asked for.
    missed: bool,
}

impl Match<'_> {
    /// Waits for the end of the match, or asks for it. Says why it ended.
    fn watch(&mut self, began: Instant) -> HostResult<String> {
        let (o, mcc) = (self.o, self.mcc);
        let mut playing: Option<Instant> = None;
        let mut leaving: Option<(Instant, &str)> = None;
        let mut told = began;
        let mut forge = o.save_forge_at;
        loop {
            match self.window {
                Some(_) => live::events(0.008),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
            match mcc.state() {
                MatchState::Ended { reason, message } => {
                    return match leaving {
                        Some((_, why)) => Ok(why.into()),
                        // The end of a mission, or of a match with a limit.
                        None if o.request.is_some() && reason == 0 => {
                            self.completed = true;
                            Ok("it is over".into())
                        }
                        None => Err(HostError(format!(
                            "the match ended by itself, reason {reason} {message}"
                        ))),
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
            if playing.is_some() && leaving.is_none() {
                self.tally.see(steps::finished(), mcc.frames());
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
            self.keep_saves()?;
            self.controllers();
            if let Some((since, _)) = leaving {
                // While it loads the engine may not listen. Nothing has been played, so nothing is lost.
                if playing.is_none() && since.elapsed() > Duration::from_secs(3) {
                    self.leave();
                    stop(
                        if self.restart { RESTART } else { 0 },
                        "stopped while it loaded",
                    );
                }
                if since.elapsed() > Duration::from_secs(20) {
                    return Err(HostError("the match does not end".into()));
                }
                if let Some(pause) = &mut self.pause {
                    pause.tick(self.native, self.input);
                }
                continue;
            }
            if forge > 0 && steps::finished() >= forge {
                forge = 0;
                if mcc.save_layout().is_none() {
                    return Err(HostError("this match has no Forge map to save".into()));
                }
            }
            let long = playing.is_some_and(|p| {
                o.seconds > 0 && p.elapsed() > Duration::from_secs(u64::from(o.seconds))
            });
            let why = if let Some(why) = self.menu() {
                why
            } else if o.give_way && live::untouched_for() < began.elapsed().as_secs_f64() {
                "somebody is using the Mac"
            } else if o.end_tick > 0 && steps::finished() >= o.end_tick {
                "the last step asked for"
            } else if long {
                "the time asked for"
            } else {
                continue;
            };
            leaving = Some((Instant::now(), why));
            mcc.request_exit();
        }
    }

    /// The loading page goes when the game has a picture of its own to show. Then whoever has no controller is asked for.
    fn show_game(&mut self) {
        let Some(pause) = &mut self.pause else { return };
        if self.shown_at.is_some_and(|n| self.mcc.frames() > n + 1) {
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
    fn leave(&self) {
        // The match was played. Without this the lobby only asks for a button once more.
        if let Err(e) = self.try_leave() {
            note(&format!("nothing left for the lobby: {e}"));
        }
    }
    fn try_leave(&self) -> HostResult<()> {
        let (Some(request), Some(pause)) = (&self.o.request, &self.pause) else {
            return Ok(());
        };
        let folders = &self.o.folders;
        let places = Places::open(&folders.private, &folders.game).map_err(HostError)?;
        let ended = Ended {
            seats: pause.holders(),
            completed: self.completed && matches!(request.mode, Some(1 | 2)),
        };
        places.leave(&ended).map_err(HostError)?;
        // Nobody wants to go on with a mission that is over.
        if let Some(progress) = Progress::of(request).filter(|_| self.completed) {
            let finished = true;
            let progress = Progress {
                finished,
                ..progress
            };
            places.note(&progress).map_err(HostError)?;
        }
        Ok(())
    }

    /// Everybody gets their own controller, and hn-input hears when nobody is missed and the match runs: then it stops
    /// looking for more.
    fn controllers(&mut self) {
        let Some(native) = self.native else { return };
        self.reseat.tick(native, false);
        let quiet = |p: &Pause| p.is_complete() && !p.is_open();
        let on = self.reseat.is_done() && self.pause.as_ref().is_none_or(quiet);
        if on != self.in_match {
            self.in_match = on;
            native.set_in_match(on);
        }
    }

    /// The players' menu. Gives the reason to leave, if they do.
    fn menu(&mut self) -> Option<&'static str> {
        let pressed = self.mcc.take_menu_press();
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
        if pause.is_open() {
            live::silence(self.input);
        }
        if let Some(script) = &mut self.pause_script {
            script.tick(self.input);
        }
        let choice = pause.tick(self.native, self.input);
        if let (Some(styles), Some(seats)) = (pause.take_styles(), &self.seats) {
            for (player, style) in styles.into_iter().enumerate() {
                seats.set_style(player, style);
            }
        }
        match choice? {
            Choice::Open => {
                note(&format!("the menu is open, step {}", steps::finished()));
                self.mcc.set_paused(true);
                live::silence(self.input);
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
                self.restart = true;
                return Some("the players start again");
            }
            Choice::Leave => {
                if self.pause_script.is_some() {
                    println!("[app] return to lobby at {}", live::unix_ms());
                }
                return Some("the players go back to the menu");
            }
        }
        None
    }

    /// Checkpoints and Forge maps.
    fn keep_saves(&self) -> HostResult<()> {
        let saved = self.mcc.take_saved_game();
        if let Some(game) = saved.filter(|_| self.o.film.is_none()) {
            let folder = self.o.folders.private.join("Saved games");
            let name = format!("{}-{}.save", self.game.id, self.o.start.map);
            // Whole or not at all: a power cut must not leave half a saved game.
            let (new, file) = (folder.join("new"), folder.join(name));
            std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(&new, game))
                .and_then(|()| std::fs::rename(&new, &file))
                .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
            note(&format!("saved game in {}", file.display()));
            // Beside it: how many players and which difficulty, for "Continue" in the lobby. The match goes on without.
            if let Some(progress) = self.o.request.as_ref().and_then(Progress::of) {
                let folders = &self.o.folders;
                let kept = Places::open(&folders.private, &folders.game)
                    .and_then(|places| places.note(&progress));
                if let Err(e) = kept {
                    note(&format!("nothing noted beside it: {e}"));
                }
            }
        }
        if let Some((_, result)) = self.mcc.take_save_result() {
            note(&format!("Forge map: {result:?}"));
            if let Some(pause) = &self.pause {
                pause.saved(match result {
                    SaveResult::Saved(_) => "Map saved. You’ll find it in the lobby.",
                    _ => "The map was not saved.",
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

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
