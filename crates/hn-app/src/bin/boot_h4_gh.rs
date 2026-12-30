//! Starts Halo 4 or Halo 2 Anniversary multiplayer (Groundhog) as a program of its own, first written beside `play.rs`
//! while that was being finished. Both converted engines are linked in; one is loaded per start. **It is not the app's
//! path:** it has no Direct3D thread (`apart.rs`), takes no shortcuts, reads no `drawn` lists and takes all pipelines
//! out at once. A pass here says nothing about those.
//!
//! What differs from Halo 3: no Waves companions, XAudio 2.7 on top of the mixer, the Windows functions of `hn-h4`, and
//! an archive in several shards (`hn_metal::folder`).
#[path = "../copies.rs"]
mod copies;
#[path = "../pictures.rs"]
mod pictures;
#[path = "../processor.rs"]
mod processor;
#[path = "../shader_compiler.rs"]
mod shader_compiler;

use copies::known_uploads;
use hn_abi::{
    D3D11Backend, HostError, HostResult, ImageLoader, InputHost, MccHost, Win32Host,
    hooks::{call_guest_at, hn_thread_block},
    image::ConvertedImage,
    install_fault_net, loud_stop,
    memory::{MemoryRange, Protection, image_base},
    services::{AudioOutput, GraphicsObjects, MatchOptions, MatchState, PadState, blocking},
    stop,
};
use hn_audio::{AudioServices, XAudioHost};
use hn_d3d11::Direct3D;
#[cfg(feature = "default-hooks")]
use hn_hooks_default as _;
use hn_image::Loader;
use hn_input::{Input, Native, Playback, Script, xinput};
use hn_mcc::{EngineRules, Folders, Mcc, Parts, Settings, Table, on_game_thread};
use hn_metal::{archive::Archive, folder, gpu::Gpu, shapes::ShapeList, stamp::os_build, warmup};
use hn_present::{
    GameWindow, MetalPresenter, Mode, Screen, Setup as ScreenSetup,
    framelog::{Columns, Entry, write_csv},
};
use hn_shaders::texts::TextShaders;
use hn_turn::Turns;
use hn_win32::{MappedFolder, Setup, Windows, start_image};
use objc2_metal::MTLDevice;
use pictures::Album;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
    ptr::NonNull,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The game's name for the folder of the collection.
const NAME: &str = "Halo";
const HZ: f64 = 120.0;
const USAGE: &str = "\
usage: boot_h4_gh halo4|groundhog --game DIR --private DIR --archive DIR --fonts DIR [OPTIONS]
Match:   --mode N --map N --players N --variant FILE --mission N --difficulty N --insertion N --seed N
Picture: --width N --height N --quality N --smooth
Unseen:  --mute (always needed), --input SCRIPT, --end-tick N, --seconds N (of play), --shots N,N,... --frames DIR
On screen: --window at 3840 x 2160, 120 Hz
Both:    --frame-log FILE, --trace (where a fault happened),
         --record-uploads FILE (adds the textures of this match to ARCHIVE/uploads.list's form)";

static TURNS: Turns = Turns::new();

/// With `--trace`: a fault also prints the functions it happened in (`g_20d0d4` is the engine's own offset), then ends
/// like the net does. For looking for a mistake; the net's own handler stays for everything else.
fn trace_faults() {
    unsafe extern "C" {
        fn backtrace(places: *mut *mut libc::c_void, most: i32) -> i32;
        fn backtrace_symbols_fd(places: *const *mut libc::c_void, count: i32, file: i32);
    }
    extern "C" fn fault(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
        let mut places = [std::ptr::null_mut(); 48];
        // SAFETY: macOS gives a valid record; the two functions get room for what they are told, and need no memory.
        unsafe {
            // The function itself, which a list of return addresses leaves out if it calls nothing.
            let here = (*(*context.cast::<libc::ucontext_t>()).uc_mcontext)
                .__ss
                .__pc;
            backtrace_symbols_fd(&(here as *mut libc::c_void), 1, 2);
            let count = backtrace(places.as_mut_ptr(), places.len() as i32);
            backtrace_symbols_fd(places.as_ptr(), count, 2);
            let at = (*info).si_addr() as u64;
            eprintln!("signal {signal} at {at:#x}");
            libc::_exit(hn_abi::exit_code_for(signal))
        }
    }
    for signal in [libc::SIGSEGV, libc::SIGBUS] {
        // SAFETY: an all-zero `sigaction` is valid, and the handler has the form SA_SIGINFO asks for.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = fault as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// What the two engines do not share.
struct Game {
    rules: &'static EngineRules,
    verify: fn(&Path) -> HostResult<Vec<PathBuf>>,
    install: fn(),
    /// The engine, then Bink.
    images: fn() -> HostResult<[&'static ConvertedImage; 2]>,
    steps: unsafe fn(*const u8) -> Option<u32>,
    first: fn() -> MatchOptions,
}

#[cfg(hn_game)]
mod converted {
    use super::*;
    unsafe extern "C" {
        static hn_converted_halo4: ConvertedImage;
        static hn_converted_groundhog: ConvertedImage;
        static hn_converted_bink2w64: ConvertedImage;
    }
    // SAFETY, for both: constants of the converted files.
    pub fn halo4() -> HostResult<[&'static ConvertedImage; 2]> {
        unsafe { Ok([&hn_converted_halo4, &hn_converted_bink2w64]) }
    }
    pub fn groundhog() -> HostResult<[&'static ConvertedImage; 2]> {
        unsafe { Ok([&hn_converted_groundhog, &hn_converted_bink2w64]) }
    }
}
#[cfg(not(hn_game))]
mod converted {
    use super::*;
    pub fn halo4() -> HostResult<[&'static ConvertedImage; 2]> {
        Err(HostError(
            "this build has no game in it; see crates/hn-app/build.rs".into(),
        ))
    }
    pub use halo4 as groundhog;
}

static HALO4: Game = Game {
    rules: &hn_h4::RULES,
    verify: hn_h4::files::verify_all,
    install: hn_h4::shims::install,
    images: converted::halo4,
    steps: hn_h4::clock::finished_steps,
    first: hn_h4::presets::haven_slayer_2p,
};
static GROUNDHOG: Game = Game {
    rules: &hn_groundhog::RULES,
    verify: hn_groundhog::files::verify_all,
    install: hn_groundhog::install,
    images: converted::groundhog,
    steps: hn_groundhog::clock::finished_steps,
    first: hn_groundhog::lockdown_slayer_2p,
};

/// Which game step it is, as `steps.rs` does it for Halo 3.
mod steps {
    use super::*;
    static INDEX: AtomicU32 = AtomicU32::new(u32::MAX);
    static READER: AtomicUsize = AtomicUsize::new(0);
    static FINISHED: AtomicU32 = AtomicU32::new(0);

    pub fn set(index: u32, game: &'static Game) {
        READER.store(std::ptr::from_ref(game) as usize, Relaxed);
        INDEX.store(index, Relaxed);
    }
    pub fn finished() -> u32 {
        FINISHED.load(Relaxed)
    }
    /// For game threads that hold the turn.
    pub fn look() -> u32 {
        let (index, game) = (INDEX.load(Relaxed), READER.load(Relaxed) as *const Game);
        if index != u32::MAX && !game.is_null() {
            // SAFETY: a static, a game thread with the turn, and the engine's own index.
            if let Some(now) = unsafe { ((*game).steps)(hn_thread_block(index)) } {
                FINISHED.store(now, Relaxed);
            }
        }
        finished()
    }
}

struct Pads {
    input: Arc<Input>,
    script: Option<Mutex<(Playback, u32)>>,
}
impl InputHost for Pads {
    fn pad(&self, player: usize) -> Option<PadState> {
        let now = steps::look();
        if let Some(script) = &self.script {
            let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
            if now > script.1 {
                script.0.set_tick(now);
                script.1 = now;
            }
        }
        self.input.pad(player)
    }
    fn rumble(&self, player: usize, low: u16, high: u16) {
        self.input.rumble(player, low, high);
    }
}

#[derive(Clone)]
struct Options {
    folders: [PathBuf; 4],
    start: MatchOptions,
    table: Table,
    mute: bool,
    window: bool,
    input: Option<PathBuf>,
    end_tick: u32,
    seconds: u32,
    shots: Vec<u32>,
    frames: PathBuf,
    frame_log: Option<PathBuf>,
    uploads: Option<PathBuf>,
}
const GAME: usize = 0;
const PRIVATE: usize = 1;
const ARCHIVE: usize = 2;
const FONTS: usize = 3;

impl Options {
    fn read(game: &Game, args: &[String]) -> Result<Self, String> {
        let settings = Settings {
            smooth: false,
            volume: None,
            ..Settings::default()
        };
        let mut o = Self {
            folders: Default::default(),
            start: (game.first)(),
            table: Table {
                settings,
                teams: None,
                names: vec![],
            },
            mute: false,
            window: false,
            input: None,
            end_tick: 0,
            seconds: 0,
            shots: vec![],
            frames: PathBuf::new(),
            frame_log: None,
            uploads: None,
        };
        let mut args = args.iter();
        while let Some(word) = args.next() {
            match word.as_str() {
                "--mute" => {
                    o.mute = true;
                    continue;
                }
                "--window" => {
                    o.window = true;
                    let s = &mut o.table.settings;
                    (s.width, s.height, s.smooth) = (3840, 2160, true);
                    continue;
                }
                "--trace" => {
                    trace_faults();
                    continue;
                }
                "--smooth" => {
                    o.table.settings.smooth = true;
                    continue;
                }
                _ => {}
            }
            let value = args.next().ok_or_else(|| format!("{word} needs a value"))?;
            macro_rules! number {
                () => {
                    value
                        .parse()
                        .map_err(|_| format!("{word}: {value} is not a number that fits"))?
                };
            }
            let settings = &mut o.table.settings;
            match word.as_str() {
                "--game" => o.folders[GAME] = value.into(),
                "--private" => o.folders[PRIVATE] = value.into(),
                "--archive" => o.folders[ARCHIVE] = value.into(),
                "--fonts" => o.folders[FONTS] = value.into(),
                "--mode" => o.start.mode = number!(),
                "--map" => o.start.map = number!(),
                "--players" => o.start.players = number!(),
                "--variant" => o.start.variant = (!value.is_empty()).then(|| value.clone()),
                "--mission" => o.start.mission = number!(),
                "--difficulty" => o.start.difficulty = number!(),
                "--insertion" => o.start.insertion = number!(),
                "--seed" => o.start.seed = Some(number!()),
                "--width" => settings.width = number!(),
                "--height" => settings.height = number!(),
                "--quality" => settings.quality = number!(),
                "--input" => o.input = Some(value.into()),
                "--end-tick" => o.end_tick = number!(),
                "--seconds" => o.seconds = number!(),
                "--frames" => o.frames = value.into(),
                "--frame-log" => o.frame_log = Some(value.into()),
                "--record-uploads" => o.uploads = Some(value.into()),
                "--shots" => {
                    o.shots = value
                        .split(',')
                        .map(|n| n.trim().parse())
                        .collect::<Result<_, _>>()
                        .map_err(|_| format!("--shots: {value} is not a list of numbers"))?;
                }
                _ => return Err(format!("not understood: {word}")),
            }
        }
        if o.folders.iter().any(|f| !f.is_absolute()) {
            return Err("the four folders need full paths".into());
        }
        if !o.shots.is_empty() && !o.frames.is_absolute() {
            return Err("--shots needs --frames with a full path".into());
        }
        if o.window && (o.input.is_some() || !o.shots.is_empty()) {
            return Err("--input and --shots are for matches without a window".into());
        }
        if !o.window && !o.mute {
            return Err("a match without a window has to be silent: add --mute".into());
        }
        o.table.settings.volume = (!o.mute).then_some(80);
        Ok(o)
    }
}

fn note(what: &str) {
    println!("[app] {what}");
}
fn metal(e: String) -> HostError {
    HostError(e)
}
fn read(path: &Path) -> HostResult<Vec<u8>> {
    std::fs::read(path).map_err(|e| HostError(format!("{}: {e}", path.display())))
}
/// Adds the textures of this match to a file in that form.
fn record_uploads(file: &Path) -> HostResult<()> {
    const SHADER_READS: u32 = 0x8;
    const DEPTH: u32 = 0x40;
    let old = if file.exists() { read(file)? } else { vec![] };
    let mut lines: BTreeSet<String> = String::from_utf8_lossy(&old)
        .lines()
        .map(str::to_owned)
        .collect();
    for (width, height, levels, format, bind) in hn_h4::direct3d11_1::textures_made() {
        if bind & (SHADER_READS | DEPTH) != SHADER_READS {
            continue;
        }
        let format = hn_d3d11::formats::texture_format(format, false).map_err(HostError)?;
        let levels = if levels == 0 {
            32 - width.max(height).leading_zeros()
        } else {
            levels
        };
        lines.insert(format!("{} {width} {height} {levels}", format.metal.0));
    }
    let text: String = lines
        .iter()
        .map(|l| {
            format!(
                "{l}
"
            )
        })
        .collect();
    std::fs::write(file, text).map_err(|e| HostError(format!("{}: {e}", file.display())))
}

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

fn load(game: &'static Game, o: &Options) -> HostResult<Loaded> {
    let images = (game.images)()?;
    let folders = Folders::open(&o.folders[PRIVATE], &o.folders[GAME])?;
    let paths = (game.verify)(folders.game())?;

    (game.install)();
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
    let output = match o.mute {
        true => AudioOutput::Silent,
        false => AudioOutput::Speakers,
    };
    let audio = XAudioHost::new(services).install(output)?;
    hn_h4::xaudio27::install(services);

    let mapped = folders.clone();
    let user_folder = folders.private().join("Windows");
    std::fs::create_dir_all(&user_folder)
        .map_err(|e| HostError(format!("{}: {e}", user_folder.display())))?;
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
    hn_win32::install(Setup {
        turns: &TURNS,
        name: NAME.into(),
        game_folder: folders.game().into(),
        user_folder,
        command_line: "mcc.exe".into(),
        module_paths: paths.iter().map(place).collect::<HostResult<_>>()?,
        mapped: vec![MappedFolder {
            windows: hn_mcc::DRIVE.into(),
            root: folders.private().into(),
            on_this_mac: Box::new(move |path| mapped.on_this_mac(path)),
        }],
    })?;

    // Bink first: the engine's imports go to an image that is there.
    let mut engine = None;
    for (n, (image, path)) in images.iter().zip(&paths).enumerate().rev() {
        if image.base != image_base(n as u32) {
            return Err(HostError(format!(
                "{} was converted for another place",
                path.display()
            )));
        }
        let range = Loader.load(image, path, &Windows)?;
        if n == 0 {
            engine = Some(range);
        }
    }
    let engine = engine.ok_or_else(|| HostError("no engine".into()))?;
    let index = Loader.image(engine.address).and_then(|i| i.thread_index());
    steps::set(
        index.ok_or_else(|| HostError("the engine has no thread data".into()))?,
        game,
    );
    Ok(Loaded {
        folders,
        input,
        audio,
        engine,
    })
}

/// Bink's own start-up code, then the engine's.
fn start_code() -> HostResult<()> {
    on_game_thread(&TURNS, |ctx| {
        for slot in (0..2).rev() {
            // SAFETY: the registers of this new game thread, which holds the turn.
            unsafe { start_image(ctx, image_base(slot)) }?;
        }
        Ok(())
    })?
}

fn graphics(
    o: &Options,
    archive: &'static Archive,
    presenter: &'static MetalPresenter,
) -> HostResult<(&'static Direct3D, GraphicsObjects)> {
    let place = |address: u64| {
        NonNull::new(address as *mut u8).ok_or_else(|| HostError("memory at 0".into()))
    };
    let game = hn_d3d11::com::GameSide {
        address_of: Box::new(|function| Loader.address_of(function)),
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
        blocking: Box::new(|wait| blocking(&TURNS, wait)),
        // SAFETY: hn-d3d11 passes on what a host function was called with.
        call: Box::new(|ctx, function, args| unsafe { call_guest_at(ctx, function, args) }),
    };
    let direct3d = keep(Direct3D::new(game, archive)?);
    direct3d.ask_for_step(|| u64::from(steps::look()))?;
    let s = &o.table.settings;
    let objects = direct3d.create(s.width, s.height, archive, presenter)?;
    // SAFETY: just made, with the turn; the engine has not started.
    unsafe { hn_h4::direct3d11_1::install(&Loader, &Windows, &objects) }?;
    Ok((direct3d, objects))
}

fn presenter(o: &Options) -> HostResult<&'static MetalPresenter> {
    let device = hn_metal::device().map_err(metal)?;
    let queue = device
        .newCommandQueue()
        .ok_or_else(|| HostError("no Metal queue for the screen".into()))?;
    let mut setup = ScreenSetup::new(queue);
    (setup.width, setup.height) = (o.table.settings.width, o.table.settings.height);
    setup.hz = HZ;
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

fn open_window(o: &Options, presenter: &MetalPresenter) -> HostResult<GameWindow> {
    let main = objc2::MainThreadMarker::new()
        .ok_or_else(|| HostError("the window belongs to the main thread".into()))?;
    let s = &o.table.settings;
    let screen = Screen::exact(main, s.width, s.height, HZ)?;
    note(&format!("screen: {}", screen.about));
    let layer = presenter
        .layer()
        .ok_or_else(|| HostError("the presenter has no layer".into()))?;
    GameWindow::open(&screen, &layer, Mode::default(), "Halo Native")
}

/// Processor time of the whole program so far, in seconds.
fn processor_time() -> f64 {
    // SAFETY: room for the answer.
    unsafe {
        let mut u: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut u);
        let s = |t: libc::timeval| t.tv_sec as f64 + f64::from(t.tv_usec) / 1e6;
        s(u.ru_utime) + s(u.ru_stime)
    }
}

fn play(game: &'static Game, o: &Options) -> HostResult<()> {
    let script = match &o.input {
        Some(file) => Some(
            String::from_utf8_lossy(&read(file)?)
                .parse::<Script>()
                .map_err(|e| HostError(e.to_string()))?,
        ),
        None => None,
    };
    let began = Instant::now();
    let loaded = load(game, o)?;
    let ms = || began.elapsed().as_millis();
    note(&format!("engine loaded, {} ms", ms()));

    let texts =
        TextShaders::read(&read(&o.folders[ARCHIVE].join("startup.texts"))?).map_err(metal)?;
    let device = hn_metal::device().map_err(metal)?;
    let os = os_build().map_err(metal)?;
    let shards = folder::confirm(&o.folders[ARCHIVE], &os, VERSION).map_err(metal)?;
    let count = shards.len();
    let archive = Archive::open_all(&device, shards).map_err(metal)?;
    archive.require_all();
    let archive = keep(archive);
    note(&format!(
        "{} pipelines ready from {count} archives, 0 missing, {} ms",
        archive.entries().count(),
        ms()
    ));
    let shapes = ShapeList::for_packages(archive.packages()).map_err(metal)?;
    let gpu = Gpu::new(device, shapes).map_err(metal)?;
    hn_d3d11::uploads::RECORD.store(o.uploads.is_some(), std::sync::atomic::Ordering::Relaxed);
    if o.uploads.is_some() {
        hn_h4::direct3d11_1::record_textures_made();
    }
    let known = known_uploads(&o.folders[ARCHIVE].join("uploads.list"))?;
    let done = objc2::rc::autoreleasepool(|_| {
        Ok::<_, String>(warmup::run(&gpu)? + warmup::uploads(&gpu, &known)?)
    })
    .map_err(metal)?;
    drop(gpu);
    note(&format!(
        "warm-up: {done} operations, {} ms, over at {}",
        ms(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |t| t.as_millis())
    ));

    let presenter = presenter(o)?;
    let window = o.window.then(|| open_window(o, presenter)).transpose()?;
    let native = o
        .window
        .then(|| Native::start(loaded.input.clone(), Default::default()));
    let options = o.clone();
    let (direct3d, objects) = on_game_thread(&TURNS, move |_| {
        shader_compiler::install(texts)?;
        graphics(&options, archive, presenter)
    })??;
    start_code()?;
    note(&format!(
        "the engine's own start-up code has run, {} ms",
        ms()
    ));

    let script = script.map(|script| {
        let playback = Playback::new(loaded.input.clone(), script, o.start.players as usize);
        Mutex::new((playback, 0))
    });
    let parts = Parts {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
        graphics: direct3d,
        input: keep(Pads {
            input: loaded.input,
            script,
        }),
        large_groups: true,
    };
    let mcc = Mcc::new(
        parts,
        game.rules,
        loaded.engine,
        loaded.folders,
        o.folders[FONTS].clone(),
    );
    mcc.set_table(o.table.clone());
    mcc.start(&o.start, objects)?;

    let mut log = Vec::new();
    let message = watch(o, &mcc, window.as_ref(), presenter, &mut log, began)?;
    direct3d.finish();
    log.extend(presenter.log().take_all());
    if let Some(file) = &o.frame_log {
        let mut text = Vec::new();
        write_csv(&mut text, &[], &log, Columns::All)
            .and_then(|()| std::fs::write(file, text))
            .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    }
    if let Some(file) = &o.uploads {
        record_uploads(file)?;
        // And the exact copies, for `copies.json` beside the archive.
        let file = file.with_extension("copies.json");
        let mut all: BTreeSet<_> = copies::exact_copies(&file)?.into_iter().collect();
        all.extend(hn_d3d11::uploads::seen());
        std::fs::write(&file, serde_json::json!(all).to_string())
            .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
    }
    let counts = presenter.counts();
    println!(
        "played {} steps, {} pictures in {:.1} s; {message}; graphics errors {}; sound {:?}",
        steps::finished(),
        mcc.frames(),
        began.elapsed().as_secs_f64(),
        counts.gpu_errors,
        loaded.audio.take_turn_report(),
    );
    drop(native);
    if let Some(window) = window {
        window.close();
    }
    // Engine threads may still be there, so nothing is taken apart.
    stop(0, "the match is over")
}

/// Waits for the end of the match, or asks for it. Says why it ended.
fn watch(
    o: &Options,
    mcc: &Mcc,
    window: Option<&GameWindow>,
    presenter: &MetalPresenter,
    log: &mut Vec<Entry>,
    began: Instant,
) -> HostResult<String> {
    let mut playing: Option<Instant> = None;
    let mut leaving: Option<(Instant, &str)> = None;
    let mut told = (Instant::now(), processor_time(), 0u32, 0u64);
    loop {
        match window {
            Some(window) => drop(window.run(0.05, || true)),
            None => std::thread::sleep(Duration::from_millis(5)),
        }
        match mcc.state() {
            MatchState::Ended { reason, message } => {
                return match leaving {
                    Some((_, why)) => Ok(why.into()),
                    None => Err(HostError(format!(
                        "the match ended by itself, reason {reason} {message}"
                    ))),
                };
            }
            MatchState::Playing if playing.is_none() => {
                note(&format!("playing, {} ms", began.elapsed().as_millis()));
                playing = Some(Instant::now());
            }
            _ => {}
        }
        let passed = told.0.elapsed().as_secs_f64();
        if passed > 1.0 {
            let now = (
                Instant::now(),
                processor_time(),
                steps::finished(),
                mcc.frames(),
            );
            log.extend(presenter.log().take());
            note(&format!(
                "{:.0} s: {:?}, step {}, {} pictures; in the last second {:.1} steps, {:.1} pictures, {:.2} cores",
                began.elapsed().as_secs_f64(),
                mcc.state(),
                now.2,
                now.3,
                f64::from(now.2.saturating_sub(told.2)) / passed,
                now.3.saturating_sub(told.3) as f64 / passed,
                (now.1 - told.1) / passed,
            ));
            told = now;
        }
        if let Some((since, _)) = leaving {
            if since.elapsed() > Duration::from_secs(10) {
                return Err(HostError("the match does not end".into()));
            }
            continue;
        }
        let long = playing.is_some_and(|p| {
            o.seconds > 0 && p.elapsed() > Duration::from_secs(u64::from(o.seconds))
        });
        let why = if mcc.take_menu_press() && o.window {
            "a player pressed the menu button"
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

fn main() -> ExitCode {
    // Before anything else: a mistake ends with a sentence and an exit code.
    install_fault_net();
    hn_eh::install_net();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let game = match args.first().map(String::as_str) {
        Some("halo4") => &HALO4,
        Some("groundhog") => &GROUNDHOG,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let options = match Options::read(game, &args[1..]) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("{why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match objc2::rc::autoreleasepool(|_| play(game, &options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("stopped: {why}");
            ExitCode::FAILURE
        }
    }
}
