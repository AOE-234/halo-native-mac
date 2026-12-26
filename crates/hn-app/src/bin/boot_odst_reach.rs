//! BOOT-ODST-REACH: Halo 3: ODST and Halo: Reach, each started for real. The same start order as `hn-app play`
//! (`src/play.rs`), with what is true of these two games: their files, rules, Windows functions, clock and pipelines.
//!
//! ```text
//! boot_odst_reach odst|reach play OPTIONS     one match; the options are hn-app's
//! boot_odst_reach odst|reach choices MENU     one line per map of the menu: the options that start it
//! ```
//! More options here: `--record-uploads FILE` keeps the texture sizes this match copies into, for `uploads.txt`;
//! `--frame-log FILE` keeps what macOS says about each picture; `--collect` finds what the pipeline
//! list lacks ([`Collector`]).
#[path = "../copies.rs"]
mod copies;
#[path = "../odst_reach.rs"]
mod odst_reach;
#[allow(dead_code)]
#[path = "../options.rs"]
mod options;
#[path = "../pictures.rs"]
mod pictures;
#[path = "../processor.rs"]
mod processor;
#[path = "../shader_compiler.rs"]
mod shader_compiler;

use copies::read_uploads;
use hn_abi::{
    D3D11Backend, HostError, HostFunction, HostResult, ImageLoader, InputHost, MccHost,
    ShaderArchive, Win32Host,
    hooks::{call_guest_at, hn_thread_block},
    image::ConvertedImage,
    install_fault_net, loud_stop,
    memory::{MemoryRange, Protection, image_base},
    pipeline::PipelineDesc,
    services::{AudioOutput, GraphicsObjects, MatchState, PadState, Pipeline, blocking},
    stop,
};
use hn_audio::{AudioServices, XAudioHost};
use hn_d3d11::{
    Direct3D,
    archive::{Bindings, PipelineBinding},
};
use hn_image::Loader;
use hn_input::{Input, Native, Playback, Script, xinput};
use hn_mcc::{EngineRules, Folders, Mcc, Parts, on_game_thread};
use hn_metal::{
    archive::Archive,
    folder,
    gpu::Gpu,
    shapes::ShapeList,
    stamp::os_build,
    warmup::{self, Upload},
};
use hn_present::{GameWindow, MetalPresenter, Screen, Setup as ScreenSetup, framelog};
use hn_shaders::{state::canonical, texts::TextShaders};
use hn_turn::Turns;
use hn_win32::{MappedFolder, Setup, Windows, start_image};
use objc2_metal::MTLDevice;
use odst_reach::{clock_loops, direct3d, old_sound};
use options::Options;
use pictures::Album;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
    ptr::NonNull,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime},
};

// Links the library that defines the hooks.
#[cfg(feature = "default-hooks")]
use hn_hooks_default as _;

static TURNS: Turns = Turns::new();

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The game's name for the folder of the collection, as in `C:\Halo`.
const NAME: &str = "Halo";
/// The screen a visible match needs.
const HZ: f64 = 120.0;
/// Place of the number of finished steps in an engine's clock.
const STEPS: usize = 0xc;

/// What is true of one of the two games.
struct Game {
    name: &'static str,
    rules: &'static EngineRules,
    slot: u32,
    verify: fn(&Path) -> HostResult<Vec<PathBuf>>,
    functions: fn(&[HostFunction]) -> Vec<HostFunction>,
    /// Below the game's folder: where the Waves companion makes a folder for its settings.
    sound_settings: &'static str,
    /// Place of the clock's address in the engine's data for a thread. Read from the engine's own "how many steps"
    /// (`halo3odst.dll` 10eb46, `haloreach.dll` 5c416).
    clock: usize,
    /// Texture sizes for which Apple's driver makes a program of its own: every one the maps were seen to copy into.
    uploads: &'static str,
    /// It insists on Direct3D 11.1.
    newer_direct3d: bool,
}
static ODST: Game = Game {
    name: "Halo 3: ODST",
    rules: &hn_odst::RULES,
    slot: hn_odst::files::ENGINE_SLOT,
    verify: hn_odst::files::verify_all,
    functions: hn_odst::imports::table,
    sound_settings: r"halo3odst\waves\Plug-In Settings\",
    clock: 0xc8,
    uploads: hn_odst::UPLOADS,
    newer_direct3d: false,
};
static REACH: Game = Game {
    name: "Halo: Reach",
    rules: &hn_reach::RULES,
    slot: hn_reach::files::ENGINE_SLOT,
    verify: hn_reach::files::verify_all,
    functions: hn_reach::imports::table,
    sound_settings: r"haloreach\waves\Plug-In Settings\",
    clock: 0xa0,
    uploads: hn_reach::UPLOADS,
    newer_direct3d: true,
};

fn note(what: &str) {
    println!("[app] {what}");
}
fn metal(e: String) -> HostError {
    HostError(e)
}
fn read(path: &Path) -> HostResult<Vec<u8>> {
    std::fs::read(path).map_err(|e| HostError(format!("{}: {e}", path.display())))
}
/// For what lives as long as the program.
fn keep<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}

// --- which game step it is ---

/// The engine's number for its data of a thread, and the place of its clock there.
static CLOCK: OnceLock<(u32, usize)> = OnceLock::new();
static FINISHED: AtomicU32 = AtomicU32::new(0);

/// Steps finished so far, as last seen.
fn finished() -> u32 {
    FINISHED.load(Relaxed)
}
/// Reads the engine's clock if this thread has one. For game threads that hold the turn.
fn look() -> u32 {
    if let Some(&(index, place)) = CLOCK.get() {
        // SAFETY: a game thread with the turn, and the engine's own index and place; the clock lives as long as the
        // engine shows its address there.
        unsafe {
            let clock = hn_thread_block(index).add(place).cast::<*const u8>().read();
            if !clock.is_null() {
                FINISHED.store(clock.add(STEPS).cast::<u32>().read_unaligned(), Relaxed);
            }
        }
    }
    finished()
}

/// The controllers of the match: live ones, or a script that follows the game's steps.
struct Pads {
    input: Arc<Input>,
    script: Option<Mutex<(Playback, u32)>>,
}
impl InputHost for Pads {
    fn pad(&self, player: usize) -> Option<PadState> {
        let now = look();
        if let Some(script) = &self.script {
            let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
            // While it loads, the engine's clock may start again.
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

// --- the engine ---

/// The engine, then its companions, in the order of [`Game::verify`].
#[cfg(hn_game)]
fn converted(game: &Game) -> HostResult<[&'static ConvertedImage; 6]> {
    unsafe extern "C" {
        static hn_converted_halo3odst: ConvertedImage;
        static hn_converted_haloreach: ConvertedImage;
        static hn_converted_bink2w64: ConvertedImage;
        static hn_converted_l360: ConvertedImage;
        static hn_converted_q10: ConvertedImage;
        static hn_converted_waveshell_xbox: ConvertedImage;
        static hn_converted_waveslibdll: ConvertedImage;
    }
    // SAFETY: constants of the converted files.
    unsafe {
        Ok([
            match game.slot {
                hn_odst::files::ENGINE_SLOT => &hn_converted_halo3odst,
                _ => &hn_converted_haloreach,
            },
            &hn_converted_bink2w64,
            &hn_converted_l360,
            &hn_converted_q10,
            &hn_converted_waveshell_xbox,
            &hn_converted_waveslibdll,
        ])
    }
}
#[cfg(not(hn_game))]
fn converted(_: &Game) -> HostResult<[&'static ConvertedImage; 6]> {
    Err(HostError(
        "this build has no game in it; see checks/BOOT-ODST-REACH.zsh".into(),
    ))
}
/// Where the images of [`converted`] go.
fn slots(game: &Game) -> [u32; 6] {
    [game.slot, 1, 2, 3, 4, 5]
}

struct Loaded {
    folders: Folders,
    input: Arc<Input>,
    audio: &'static XAudioHost,
    engine: MemoryRange,
}

/// Windows, sound, controllers and the engine with its companions, up to where the engine's own code could run.
fn load(game: &Game, o: &Options) -> HostResult<Loaded> {
    let images = converted(game)?;
    let folders = Folders::open(&o.folders.private, &o.folders.game)?;
    let paths = (game.verify)(folders.game())?;

    // Only what hn-win32 does not have itself; exceptions and setjmp are hn-eh's in every case.
    let there = hn_win32::all_functions();
    let mut own = (game.functions)(&there);
    own.retain(|f| {
        !there
            .iter()
            .any(|t| t.finished && t.name == f.name && t.dll.eq_ignore_ascii_case(f.dll))
    });
    hn_win32::provide(&own);
    old_sound::provide(&there);
    clock_loops::provide(&there);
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

    let mapped = folders.clone();
    let own_folder = |name: &str| {
        let folder = folders.private().join(name);
        let made = std::fs::create_dir_all(&folder);
        made.map_err(|e| HostError(format!("{}: {e}", folder.display())))?;
        HostResult::Ok(folder)
    };
    let user_folder = own_folder("Windows")?;
    // The one folder the game makes among its own files, which nobody may change.
    let sound_settings = own_folder("Sound settings")?;
    let sound_windows = format!(r"C:\{NAME}\{}", game.sound_settings);
    let (sound_root, sound_start) = (sound_settings.clone(), sound_windows.len());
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
        mapped: vec![
            MappedFolder {
                windows: hn_mcc::DRIVE.into(),
                root: folders.private().into(),
                on_this_mac: Box::new(move |path| mapped.on_this_mac(path)),
            },
            MappedFolder {
                windows: sound_windows,
                root: sound_settings,
                on_this_mac: Box::new(move |path| {
                    let below = path.get(sound_start..).unwrap_or_default();
                    Ok(sound_root.join(below.replace('\\', "/")))
                }),
            },
        ],
    })?;

    // ODST asks how large the screen is and draws no larger than that.
    let (width, height) = (o.table.settings.width, o.table.settings.height);
    hn_win32::user32::set_window(Some(hn_win32::user32::Window {
        width: width as i32,
        height: height as i32,
        visible: true,
        focused: true,
        pointer: (0, 0),
    }));

    // Companions first: the engine's imports go to an image that is there.
    let mut engine = None;
    for ((image, path), slot) in images.iter().zip(&paths).zip(slots(game)).rev() {
        if image.base != image_base(slot) {
            return Err(HostError(format!(
                "{} was converted for another place",
                path.display()
            )));
        }
        let range = Loader.load(image, path, &Windows)?;
        if slot == game.slot {
            engine = Some(range);
        }
    }
    let engine = engine.ok_or_else(|| HostError("no engine".into()))?;
    let index = Loader.image(engine.address).and_then(|i| i.thread_index());
    let index = index.ok_or_else(|| HostError("the engine has no thread data".into()))?;
    CLOCK.get_or_init(|| (index, game.clock));
    Ok(Loaded {
        folders,
        input,
        audio,
        engine,
    })
}

/// Runs the companions' own start-up code, then the engine's. What Windows does when it loads them.
fn start_code(game: &'static Game) -> HostResult<()> {
    on_game_thread(&TURNS, |ctx| {
        for slot in slots(game).into_iter().rev() {
            // SAFETY: the registers of this new game thread, which holds the turn.
            unsafe { start_image(ctx, image_base(slot)) }?;
        }
        Ok(())
    })?
}

/// The ready-built pipelines, in one archive or in several, all of them there and confirmed.
fn open_archive(o: &Options) -> HostResult<&'static Archive> {
    let device = hn_metal::device().map_err(metal)?;
    let os = os_build().map_err(metal)?;
    let archive = folder::confirm(&o.folders.archive, &os, VERSION)
        .and_then(|shards| Archive::open_all(&device, shards))
        .map_err(metal)?;
    archive.require_all();
    Ok(keep(archive))
}

/// Direct3D for the game. On a game thread, with the turn.
fn graphics(
    which: &Game,
    o: &Options,
    collect: bool,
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
    let collector = keep(Collector {
        archive,
        seen: Mutex::default(),
    });
    let (pipelines, bindings): (&'static dyn ShaderArchive, &'static dyn Bindings) = match collect {
        true => (collector, collector),
        false => (archive, archive),
    };
    let direct3d = keep(Direct3D::new(game, bindings)?);
    direct3d.ask_for_step(|| u64::from(look()))?;
    let s = &o.table.settings;
    let objects = direct3d.create(s.width, s.height, pipelines, presenter)?;
    direct3d::add(&objects, which.newer_direct3d);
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

// --- the texture sizes a match copies into ---

/// Every one so far, if this run keeps them.
static COPIED: Mutex<BTreeSet<Upload>> = Mutex::new(BTreeSet::new());

fn write_uploads(path: &Path) -> HostResult<()> {
    let mut sizes: BTreeMap<_, u32> = BTreeMap::new();
    for &(format, width, height, levels, level) in
        COPIED.lock().unwrap_or_else(PoisonError::into_inner).iter()
    {
        *sizes.entry((format, width, height, levels)).or_default() |= 1 << level;
    }
    let mut text = String::new();
    for ((format, width, height, levels), copied) in sizes {
        let _ = writeln!(text, "{format} {width} {height} {levels} {copied}");
    }
    std::fs::write(path, text).map_err(|e| HostError(format!("{}: {e}", path.display())))
}

/// Listens to Metal's own "copy a buffer into a texture". For making the lists, never while the user plays.
mod listen {
    use super::*;
    use objc2::{
        ffi,
        rc::Retained,
        runtime::{AnyObject, Imp, ProtocolObject, Sel},
        sel,
    };
    use objc2_metal::{
        MTL4CommandAllocator, MTL4CommandBuffer, MTL4CommandEncoder, MTLOrigin, MTLSize, MTLTexture,
    };

    type Copy = unsafe extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut AnyObject,
        usize,
        usize,
        usize,
        MTLSize,
        *mut ProtocolObject<dyn MTLTexture>,
        usize,
        usize,
        MTLOrigin,
        usize,
    );
    static ORIGINAL: OnceLock<Copy> = OnceLock::new();

    #[allow(clippy::too_many_arguments)]
    unsafe extern "C-unwind" fn heard(
        this: *mut AnyObject,
        name: Sel,
        from: *mut AnyObject,
        offset: usize,
        row: usize,
        image: usize,
        size: MTLSize,
        to: *mut ProtocolObject<dyn MTLTexture>,
        slice: usize,
        level: usize,
        origin: MTLOrigin,
        options: usize,
    ) {
        // SAFETY: Metal's own arguments, looked at and passed on.
        unsafe {
            let t = &*to;
            let whole = (
                t.pixelFormat().0 as u32,
                t.width() as u16,
                t.height() as u16,
                t.mipmapLevelCount() as u8,
                level as u8,
            );
            COPIED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(whole);
            if let Some(original) = ORIGINAL.get() {
                original(
                    this, name, from, offset, row, image, size, to, slice, level, origin, options,
                );
            }
        }
    }

    pub fn start() -> Option<()> {
        let device = hn_metal::device().ok()?;
        let allocator = device.newCommandAllocator()?;
        let commands = device.newCommandBuffer()?;
        commands.beginCommandBufferWithAllocator(&allocator);
        let encoder = commands.computeCommandEncoder()?;
        let object: Retained<AnyObject> =
            // SAFETY: every Metal object is an object.
            unsafe { Retained::cast_unchecked(encoder.clone()) };
        let copy = sel!(copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:);
        // SAFETY: the method has exactly the arguments of `Copy`.
        unsafe {
            let method = ffi::class_getInstanceMethod(object.class(), copy).cast_mut();
            if method.is_null() {
                return None;
            }
            let ours: Imp = std::mem::transmute::<Copy, Imp>(heard);
            let theirs = ffi::method_getImplementation(method)?;
            ORIGINAL
                .set(std::mem::transmute::<Imp, Copy>(theirs))
                .ok()?;
            ffi::method_setImplementation(method, ours);
        }
        encoder.endEncoding();
        commands.endCommandBuffer();
        allocator.reset();
        Some(())
    }
}

/// For finding what the pipeline lists lack, never for playing and never a pass: a missing pipeline is written down once,
/// and a listed one with the same shaders and targets but another blend is drawn in its place, so that one run finds more
/// than one. Without such a relative the program stops as always. A run that wrote something down ends with an error.
struct Collector {
    archive: &'static Archive,
    /// Missing, and the relative that stands in.
    seen: Mutex<HashMap<PipelineDesc, PipelineDesc>>,
}
static COLLECTED: AtomicU32 = AtomicU32::new(0);
impl Collector {
    fn relative(&self, desc: &PipelineDesc) -> Option<PipelineDesc> {
        let desc = canonical(desc);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = seen.get(&desc) {
            return Some(found.clone());
        }
        let PipelineDesc::Render(wanted) = &desc else {
            return None;
        };
        let found = self.archive.entries().find(|e| match &e.desc {
            PipelineDesc::Render(r) => {
                let mut r = r.clone();
                r.blend = wanted.blend.clone();
                r == *wanted
            }
            PipelineDesc::Compute(_) => false,
        })?;
        println!("MISSING {desc:?}");
        COLLECTED.fetch_add(1, Relaxed);
        seen.insert(desc, found.desc.clone());
        Some(found.desc.clone())
    }
}
impl ShaderArchive for Collector {
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        let found = ShaderArchive::find(self.archive, desc);
        found.or_else(|| ShaderArchive::find(self.archive, &self.relative(desc)?))
    }
    fn count(&self) -> usize {
        self.archive.count()
    }
}
impl Bindings for Collector {
    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding> {
        let found = self.archive.bindings(desc);
        found.or_else(|| self.archive.bindings(&self.relative(desc)?))
    }
}

/// Processor time of the whole program so far: the game's one turn at a time, and beside it the encoder, the sound and
/// macOS' own threads. So it is more than the turn itself.
fn processor_time() -> Duration {
    clock(libc::CLOCK_PROCESS_CPUTIME_ID)
}
fn clock(which: libc::clockid_t) -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: room for the answer.
    unsafe { libc::clock_gettime(which, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// `play`. Comes back only with an error; a match that ended well ends the program.
fn play(game: &'static Game, o: &Options, more: &More) -> HostResult<()> {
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
    let began = Instant::now();
    let loaded = load(game, o)?;
    note(&format!(
        "{} loaded, {} ms",
        game.name,
        began.elapsed().as_millis()
    ));

    // Everything Apple's driver has to make for itself is made here, before any game code runs.
    let texts =
        TextShaders::read(&read(&o.folders.archive.join("startup.texts"))?).map_err(metal)?;
    let archive = open_archive(o)?;
    note(&format!(
        "{} pipelines ready, 0 missing, {} ms",
        archive.entries().count(),
        began.elapsed().as_millis()
    ));
    let uploads = read_uploads(game.uploads)?;
    let shapes = ShapeList::for_packages(archive.packages()).map_err(metal)?;
    let gpu = Gpu::new(hn_metal::device().map_err(metal)?, shapes).map_err(metal)?;
    let done =
        objc2::rc::autoreleasepool(|_| Ok(warmup::run(&gpu)? + warmup::uploads(&gpu, &uploads)?));
    let done = done.map_err(metal)?;
    drop(gpu);
    note(&format!(
        "warm-up: {done} operations, {} ms, over at {}",
        began.elapsed().as_millis(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |t| t.as_millis())
    ));

    if more.record_uploads.is_some() {
        listen::start().ok_or_else(|| HostError("Metal's copies cannot be listened to".into()))?;
    }
    let presenter = presenter(o)?;
    let window = o.window.then(|| open_window(o, presenter)).transpose()?;
    let native = o
        .window
        .then(|| Native::start(loaded.input.clone(), Default::default()));
    let (options, collect) = (o.clone(), more.collect);
    let (direct3d, objects) = on_game_thread(&TURNS, move |_| {
        shader_compiler::install(texts)?;
        graphics(game, &options, collect, archive, presenter)
    })??;
    start_code(game)?;
    note(&format!(
        "the engine's own start-up code has run, {} ms",
        began.elapsed().as_millis()
    ));

    let parts = Parts {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
        graphics: direct3d,
        input: keep(Pads {
            input: loaded.input.clone(),
            script: script
                .map(|s| Mutex::new((Playback::new(loaded.input, s, o.start.players as usize), 0))),
        }),
        large_groups: true,
    };
    let mcc = Mcc::new(
        parts,
        game.rules,
        loaded.engine,
        loaded.folders,
        o.folders.fonts.clone(),
    );
    mcc.set_table(o.table.clone());
    mcc.start(&o.start, objects)?;

    let watched = watch(o, &mcc, window.as_ref(), began);
    if let Some(file) = &more.record_uploads {
        write_uploads(file)?;
    }
    let message = watched?;
    direct3d.finish();
    let counts = presenter.counts();
    if let Some(file) = &more.frame_log {
        let failed = |e: std::io::Error| HostError(format!("{}: {e}", file.display()));
        let mut out = std::fs::File::create(file).map_err(failed)?;
        framelog::write_csv(
            &mut out,
            &[],
            &presenter.log().take_all(),
            framelog::Columns::All,
        )
        .map_err(failed)?;
    }
    let turns = loaded.audio.take_turn_report();
    println!(
        "played {} steps, {} pictures in {:.1} s; {message}; graphics errors {}; sound {turns:?}",
        finished(),
        mcc.frames(),
        began.elapsed().as_secs_f64(),
        counts.gpu_errors,
    );
    drop(native);
    if let Some(window) = window {
        window.close();
    }
    let missing = COLLECTED.load(Relaxed);
    if missing > 0 {
        stop(3, &format!("{missing} pipelines are missing from the list"));
    }
    // Engine threads may still be there, so nothing is taken apart.
    stop(0, "the match is over")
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
    GameWindow::open(&screen, &layer, o.screen_mode, "Halo Native", || true)
}

/// Waits for the end of the match, or asks for it. Says why it ended.
fn watch(
    o: &Options,
    mcc: &Mcc,
    window: Option<&GameWindow>,
    began: Instant,
) -> HostResult<String> {
    let mut playing: Option<(Instant, u32, u64, Duration)> = None;
    let mut leaving: Option<(Instant, &str)> = None;
    let mut told = began;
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
                playing = Some((Instant::now(), finished(), mcc.frames(), processor_time()));
            }
            _ => {}
        }
        if told.elapsed() > Duration::from_secs(5) {
            told = Instant::now();
            note(&format!(
                "{:.0} s: {:?}, step {}, {} pictures",
                began.elapsed().as_secs_f64(),
                mcc.state(),
                finished(),
                mcc.frames()
            ));
        }
        if let Some((since, _)) = leaving {
            if since.elapsed() > Duration::from_secs(10) {
                return Err(HostError("the match does not end".into()));
            }
            continue;
        }
        let long = playing.is_some_and(|p| {
            o.seconds > 0 && p.0.elapsed() > Duration::from_secs(u64::from(o.seconds))
        });
        let why = if mcc.take_menu_press() && o.window {
            "a player pressed the menu button"
        } else if o.end_tick > 0 && finished() >= o.end_tick {
            "the last step asked for"
        } else if long {
            "the time asked for"
        } else {
            continue;
        };
        if let Some((since, step, pictures, processor)) = playing {
            let (steps, pictures) = (finished().saturating_sub(step), mcc.frames() - pictures);
            let (time, busy) = (since.elapsed(), processor_time() - processor);
            println!(
                "active play: {steps} steps, {pictures} pictures in {:.2} s: {:.1} steps and {:.1} pictures a second, {:.2} ms of processor time a picture, {:.2} cores",
                time.as_secs_f64(),
                f64::from(steps) / time.as_secs_f64(),
                pictures as f64 / time.as_secs_f64(),
                busy.as_secs_f64() * 1e3 / pictures.max(1) as f64,
                busy.as_secs_f64() / time.as_secs_f64(),
            );
        }
        leaving = Some((Instant::now(), why));
        mcc.request_exit();
    }
}

/// The options only this program has.
#[derive(Default)]
struct More {
    record_uploads: Option<PathBuf>,
    frame_log: Option<PathBuf>,
    collect: bool,
}
impl More {
    /// Takes them out of the words.
    fn take(words: &mut Vec<String>) -> Result<Self, String> {
        let collect = words.iter().position(|w| w == "--collect");
        let collect = collect.map(|at| words.remove(at)).is_some();
        let mut path = |name: &str| -> Result<Option<PathBuf>, String> {
            let Some(at) = words.iter().position(|w| w == name) else {
                return Ok(None);
            };
            if at + 1 >= words.len() {
                return Err(format!("{name} needs a value"));
            }
            words.remove(at);
            Ok(Some(words.remove(at).into()))
        };
        Ok(Self {
            collect,
            record_uploads: path("--record-uploads")?,
            frame_log: path("--frame-log")?,
        })
    }
}

/// For every mode and map of the menu, the options of the first rules that fit: map, mode, then the words for `play`.
macro_rules! choices {
    ($game:ident, $menu:expr) => {{
        let menu = $game::read_menu(&read(Path::new($menu))?)?;
        for mode in &menu.modes {
            for level in &mode.maps {
                let found = mode.rules.iter().filter(|r| r.fits(level)).find_map(|rule| {
                    let layout = level.layouts.iter().find(|l| rule.takes(l));
                    let layout = if rule.takes_original(level) { None } else { Some(layout?) };
                    let players = if mode.mode == 3 { 2 } else { 1 };
                    mode.options(rule, level, layout, players, 1).ok()
                });
                let Some(o) = found else {
                    return Err(HostError(format!("no rules fit {} in {}", level.name, mode.name)));
                };
                let file = $game::maps::map(o.map).map_or("?", |m| m.file);
                let mut words = format!(
                    "--mode\t{}\t--map\t{}\t--insertion\t{}\t--mission\t{}\t--players\t{}\t--variant\t{}",
                    o.mode, o.map, o.insertion, o.mission, o.players, o.variant.unwrap_or_default()
                );
                if let Some(layout) = o.layout {
                    let _ = write!(words, "\t--layout\t{layout}");
                }
                println!("{file}\t{}\t{words}", mode.id);
            }
        }
        Ok(())
    }};
}

fn run(game: &'static Game, words: &[String]) -> HostResult<()> {
    match words {
        [what, menu] if what == "choices" => match game.slot {
            hn_odst::files::ENGINE_SLOT => choices!(hn_odst, menu),
            _ => choices!(hn_reach, menu),
        },
        [what, rest @ ..] if what == "play" => {
            let mut rest = rest.to_vec();
            let more = More::take(&mut rest).map_err(HostError)?;
            let mut options = Options::read(&rest).map_err(HostError)?;
            options.start.title = game.rules.title;
            play(game, &options, &more)
        }
        _ => Err(HostError(
            "odst|reach, then play OPTIONS or choices MENU".into(),
        )),
    }
}

fn main() -> ExitCode {
    // Before anything else: a mistake ends with a sentence and an exit code.
    install_fault_net();
    hn_eh::install_net();
    let words: Vec<String> = std::env::args().skip(1).collect();
    let game = match words.first().map(String::as_str) {
        Some("odst") => &ODST,
        Some("reach") => &REACH,
        Some("--version") => {
            println!("Halo Native {VERSION}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("usage: boot_odst_reach odst|reach play OPTIONS | choices MENU");
            return ExitCode::from(2);
        }
    };
    match objc2::rc::autoreleasepool(|_| run(game, &words[1..])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("stopped: {why}");
            ExitCode::FAILURE
        }
    }
}
