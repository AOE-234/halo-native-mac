// Use the real version-70 callbacks in this private runner: it compiles the
// original modules here, without opening or patching the shared host. It dates
// from before `Mcc::with_classic`, through which the app now hands its session
// to the classic launchers (`hn-app/src/play.rs`).
macro_rules! note {
    ($($arg:tt)*) => { eprintln!("[mcc] {}", format_args!($($arg)*)) };
}
#[allow(dead_code)]
#[path = "../../hn-mcc/src/ahead.rs"]
mod ahead;
#[path = "../../hn-mcc/src/callbacks.rs"]
mod callbacks;
mod deferred;
mod depth;
#[allow(dead_code)]
#[path = "../../hn-mcc/src/engine.rs"]
mod engine;
#[allow(dead_code)]
#[path = "../../hn-mcc/src/folders.rs"]
mod folders;
#[allow(dead_code)]
#[path = "../../hn-mcc/src/frame_time.rs"]
mod frame_time;
mod misses;
#[allow(dead_code)]
#[path = "../../hn-mcc/src/options.rs"]
mod options;
mod output;
#[path = "../../hn-h2/boot/particle_probe.rs"]
mod particle_probe;
#[path = "../../hn-app/src/pictures.rs"]
mod pictures;
#[path = "../../hn-app/src/processor.rs"]
mod processor;
#[allow(dead_code)]
#[path = "../../hn-mcc/src/session.rs"]
mod session;
#[path = "../../hn-app/src/shader_compiler.rs"]
mod shader_compiler;
mod shared;
#[path = "../../hn-mcc/src/text.rs"]
mod text;
mod texts_asked;
mod timestamps;

use folders::Folders;
use hn_abi::{
    D3D11Backend, GuestCtx, HostError, HostResult, ImageLoader, Win32Host, call_guest,
    hooks::call_guest_at,
    image::ConvertedImage,
    loud_stop,
    memory::Protection,
    services::{AudioOutput, GraphicsObjects, MatchOptions, PadState, blocking},
};
use hn_audio::{AudioServices, XAudioHost};
use hn_d3d11::Direct3D;
use hn_hooks_default as _;
use hn_image::Loader;
use hn_input::{Input, xinput};
use hn_mcc::{EngineRules, NOT_STARTED, SaveResult, on_game_thread};
use hn_metal::{archive::Archive, folder, stamp::os_build};
use hn_present::{MetalPresenter, Setup};
use hn_shaders::texts::TextShaders;
use hn_turn::Turns;
use hn_win32::{MappedFolder, Windows};
use objc2_metal::MTLDevice;
use options::{PROFILE_SIZE, Table};
use session::{Fixed, Parts, Session, lock};
use std::{
    path::Path,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::*},
    },
    time::{Duration, Instant},
};
static TURNS: Turns = Turns::new();
static ELAPSED_MS: AtomicU64 = AtomicU64::new(0);
static PICTURES: AtomicU64 = AtomicU64::new(0);
static SAVED: AtomicU64 = AtomicU64::new(0);
/// 1 while the last saved picture is one single colour. A mission may still
/// fade in from black at the first one, two seconds after the start.
static FLAT: AtomicU64 = AtomicU64::new(0);
fn keep<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}
fn read(path: &Path) -> HostResult<Vec<u8>> {
    std::fs::read(path).map_err(|e| HostError(format!("{}: {e}", path.display())))
}

unsafe extern "C" {
    static hn_converted_bink2w64: ConvertedImage;
    static hn_converted_halo1: ConvertedImage;
    static hn_converted_fmodex64: ConvertedImage;
    static hn_converted_fmod_event_net64: ConvertedImage;
    static hn_converted_halo2: ConvertedImage;
    static hn_converted_mopp: ConvertedImage;
    static hn_converted_mss64: ConvertedImage;
    static hn_converted_mss64dsp_flt: ConvertedImage;
}

/// With HN_BOOT_FILES set: every file name the game asks about, and whether it is there.
fn said(name: &str, answer: HostResult<std::path::PathBuf>) -> HostResult<std::path::PathBuf> {
    static SAY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *SAY.get_or_init(|| std::env::var_os("HN_BOOT_FILES").is_some()) {
        let there = answer.as_ref().is_ok_and(|p| p.exists());
        eprintln!("[file] {} {name}", if there { "yes" } else { "no " });
    }
    answer
}

fn load(ce: bool, folders: &Folders, input: Arc<Input>) -> HostResult<()> {
    let root = folders.game();
    let paths = if ce {
        hn_h1::verify_all(root)?
    } else {
        hn_h2::verify(root)?
    };
    let module_paths = paths
        .iter()
        .map(|p| {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let relative = p.strip_prefix(root).map_err(|e| HostError(e.to_string()))?;
            Ok((name, relative.to_string_lossy().replace('/', "\\")))
        })
        .collect::<HostResult<_>>()?;
    let mapped = folders.clone();
    let mut mappings = vec![MappedFolder {
        windows: folders::DRIVE.into(),
        root: folders.private().into(),
        on_this_mac: Box::new(move |path| said(path, mapped.on_this_mac(path))),
    }];
    if !ce {
        let library = root.to_owned();
        mappings.push(MappedFolder {
            windows: r"G:\halo2\".into(),
            // hn-win32 adds this root to its write list. Never add the
            // library. G: only supplies existing, canonical inputs.
            root: folders.private().into(),
            on_this_mac: Box::new(move |path| {
                let below = path
                    .strip_prefix(r"G:\")
                    .ok_or_else(|| HostError("bad game drive".into()))?;
                let file = said(
                    path,
                    library
                        .join(below.replace('\\', "/"))
                        .canonicalize()
                        .map_err(|e| HostError(e.to_string())),
                )?;
                if !file.starts_with(&library) {
                    return Err(HostError("asset outside collection".into()));
                }
                Ok(file)
            }),
        });
    }
    let services = AudioServices {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
    };
    hn_win32::provide(&hn_eh::functions());
    hn_win32::provide(hn_d3d11::dxgi::D3D11_DLL);
    hn_win32::provide(hn_d3d11::dxgi::DXGI_DLL);
    hn_win32::provide(shader_compiler::FUNCTIONS);
    if !ce {
        shared::offline()?;
    }
    xinput::install(input);
    XAudioHost::new(services).install(AudioOutput::Silent)?;
    hn_win32::install(hn_win32::Setup {
        turns: &TURNS,
        name: "Halo".into(),
        game_folder: root.into(),
        user_folder: folders.private().join("Windows"),
        command_line: "mcc.exe".into(),
        module_paths,
        mapped: mappings,
    })?;
    // SAFETY: immutable image descriptors from the converter. Verify slots
    // and hashes before binding any of the title-specific entry points.
    if ce {
        hn_h1::audio::configure(&TURNS, AudioOutput::Silent)?;
        hn_h1::imports::install(&hn_eh::functions())?;
        let images = unsafe {
            [
                &hn_converted_halo1,
                &hn_converted_bink2w64,
                &hn_converted_fmodex64,
                &hn_converted_fmod_event_net64,
            ]
        };
        for (img, id) in images.iter().zip(hn_h1::IMAGES) {
            if img.base != id.base
                || img.size != id.size
                || hn_mcc::hex(&img.file_sha256) != id.sha256
            {
                return Err(HostError(format!("wrong conversion for {}", id.path)));
            }
        }
        for i in [1, 2, 3, 0] {
            let host = hn_h1::imports::host::Host(&Windows);
            Loader.load(
                images[i],
                &paths[i],
                if i == 1 {
                    &Windows
                } else {
                    &host as &dyn Win32Host
                },
            )?;
        }
    } else {
        let images = unsafe {
            [
                &hn_converted_halo2,
                &hn_converted_bink2w64,
                &hn_converted_mopp,
                &hn_converted_mss64,
                &hn_converted_mss64dsp_flt,
            ]
        };
        hn_h2::load(root, services, AudioOutput::Silent, images)?;
    }
    Ok(())
}

fn graphics(
    record: &'static misses::Record,
    presenter: &'static MetalPresenter,
    table: &Table,
) -> HostResult<(&'static Direct3D, GraphicsObjects)> {
    let place = |address: u64| {
        NonNull::new(address as *mut u8).ok_or_else(|| HostError("memory at 0".into()))
    };
    let game = hn_d3d11::com::GameSide {
        address_of: Box::new(|function| {
            let method = misses::bind(&shared::method(function));
            Loader.address_of(&timestamps::bind(&method))
        }),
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
    let direct3d = keep(Direct3D::new(game, record)?);
    timestamps::install(direct3d)?;
    // Capture times are milliseconds of active play, never claimed engine ticks.
    direct3d.ask_for_step(|| ELAPSED_MS.load(Acquire))?;
    let objects = direct3d.create(
        table.settings.width,
        table.settings.height,
        record,
        presenter,
    )?;
    Ok((direct3d, objects))
}

fn memory(s: &Session, size: usize) -> HostResult<u64> {
    let range = s
        .parts
        .windows
        .allocate(None, size as u64, Protection::ReadWrite)?;
    Ok(range.address)
}

/// Lays out the host object and everything it hands out. Gives its address.
fn set_up(s: &Session, number: u64, guid: u128) -> HostResult<u64> {
    let (host, events) = (
        memory(s, callbacks::OBJECT_SIZE)?,
        memory(s, callbacks::OBJECT_SIZE)?,
    );
    let mut profiles = [0; 4];
    for (i, address) in profiles.iter_mut().enumerate() {
        *address = memory(s, PROFILE_SIZE)?;
        let profile = options::profile(s.rules, &s.table.settings, i);
        // SAFETY: new memory of this size.
        unsafe { (*address as *mut [u8; PROFILE_SIZE]).write(profile) };
    }
    let guid_at = memory(s, 16)?;
    // SAFETY: new memory, and this thread holds the turn.
    unsafe {
        (guid_at as *mut [u8; 16]).write(guid_bytes(guid));
        callbacks::build(host, 0, number, s);
        callbacks::build(events, 1, number, s);
    }
    let fixed = Fixed {
        events,
        guid: guid_at,
        profiles,
    };
    s.fixed
        .set(fixed)
        .unwrap_or_else(|_| loud_stop("a match was set up twice"));
    Ok(host)
}

/// Windows keeps the first three parts of a GUID with their lowest byte first.
fn guid_bytes(guid: u128) -> [u8; 16] {
    let mut b = guid.to_be_bytes();
    b[..4].reverse();
    b[4..6].reverse();
    b[6..8].reverse();
    b
}

fn start(
    ctx: *mut GuestCtx,
    s: &'static Session,
    number: u64,
    ce: bool,
    table: hn_mcc::Table,
    variant: Option<Vec<u8>>,
) -> HostResult<()> {
    let seed = s
        .options
        .seed
        .ok_or_else(|| HostError("missing seed".into()))?;
    let host = set_up(s, number, u128::from(seed) << 64 | 0x8000_0000_0000_0001)?;
    let block = memory(s, options::BLOCK_SIZE)?;
    let wait = Windows
        .function("kernel32.dll", "WaitForSingleObject")
        .filter(|f| f.finished)
        .ok_or_else(|| HostError("missing engine wait".into()))?;
    macro_rules! launch {
        ($game:ident, $maps:expr) => {{
            use $game::mcc_host::{Bindings, launch_spec};
            let spec = launch_spec(&s.options, &table, seed)?;
            let b = Bindings {
                graphics: s.graphics,
                host: host as *mut _,
                block: block as *mut _,
                variant: variant.as_deref(),
                maps: $maps,
                extra: &|_| Ok(()),
            };
            // SAFETY: initialized game turn, aligned allocations retained to process exit.
            let started = unsafe { spec.start(ctx, &Loader, b)? };
            note!("started worker {:#x}", started.first_thread);
            loop {
                // SAFETY: wait on this launch's guest handle, yielding the turn.
                let done = match unsafe { call_guest(ctx, wait.call, &[started.first_thread, 5]) }
                    as u32
                {
                    0 => true,
                    0x102 => false,
                    code => return Err(HostError(format!("engine wait {code:#x}"))),
                };
                let reason = lock(&s.farewell).as_ref().map(|r| r.0);
                if started.ended(done, reason) {
                    let (reason, message) = lock(&s.farewell).clone().unwrap_or_default();
                    s.end(reason, message);
                    return Ok(());
                }
                if done {
                    blocking(&TURNS, || std::thread::sleep(Duration::from_millis(5)));
                }
            }
        }};
    }
    if ce {
        launch!(hn_h1, std::ptr::null_mut())
    } else {
        launch!(hn_h2, memory(s, 4 * 66)? as *mut _)
    }
}

fn run() -> HostResult<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [flag, build, game, action, map, rest @ ..] = args.as_slice() else {
        return Err(HostError(
            "need --mute BUILD h1|h2 archive|attach|audit|discover|play MAP [PLAYERS [SECONDS SCRIPT]]".into(),
        ));
    };
    if flag != "--mute"
        || !matches!(game.as_str(), "h1" | "h2")
        || !matches!(
            action.as_str(),
            "archive" | "attach" | "audit" | "discover" | "play"
        )
    {
        return Err(HostError("unsupported arguments or missing --mute".into()));
    }
    let ce = game == "h1";
    let map: i32 = map.parse().map_err(|_| HostError("bad map".into()))?;
    let campaign = match (ce, map) {
        (true, 0..=9) | (false, 30..=43) => true,
        (true, 10..=28) | (false, 44..=68) => false,
        _ => return Err(HostError("map outside title".into())),
    };
    let players = match rest {
        [] => 1 + u32::from(!campaign),
        [n, ..] => n.parse().map_err(|_| HostError("bad players".into()))?,
    };
    // Both kinds of play can go on for longer, with a script of buttons for all players.
    let (seconds, script) = match rest {
        [] | [_] => (5, None),
        [_, seconds, script] if matches!(action.as_str(), "discover" | "play") => (
            seconds
                .parse()
                .ok()
                .filter(|n| (5..=600).contains(n))
                .ok_or_else(|| HostError("bad seconds".into()))?,
            Some(
                std::fs::read_to_string(script)
                    .map_err(|e| HostError(format!("{script}: {e}")))?
                    .parse::<hn_input::Script>()
                    .map_err(|e| HostError(e.to_string()))?,
            ),
        ),
        _ => return Err(HostError("too many arguments".into())),
    };
    let rules = if ce { &hn_h1::RULES } else { &hn_h2::RULES };
    let opts = MatchOptions {
        title: rules.title,
        mode: if campaign { 1 } else { 3 },
        map,
        players,
        difficulty: 1,
        insertion: 0,
        mission: -1,
        variant: (!campaign).then(|| "game_variants/01_slayer.bin".into()),
        layout: None,
        seed: Some(0x9123_4567_89ab_cdef),
    };
    let mut settings = hn_mcc::Table::default();
    settings.settings.volume = None;
    let mut table = Table::default();
    table.settings.volume = None;
    options::check(rules, &opts, &table)?;
    let build = Path::new(build);
    let work = build.join("boot-h1-h2");
    let data = build.join(format!("{game}-archive"));
    let version = if ce {
        "h1-ce"
    } else {
        env!("CARGO_PKG_VERSION")
    };
    let mut shards = folder::confirm(&data, &os_build()?, version)?;
    let base_count: usize = {
        let counts = shards.iter().map(|(_, package)| package.count());
        counts.map(|c| c.map(|c| c.0)).sum::<Result<_, _>>()?
    };
    if base_count != if ce { 9152 } else { 13030 } {
        return Err(HostError(format!("unexpected archive size {base_count}")));
    }
    let draws = work.join("draws").join(game);
    // What real maps drew beyond the original list, which stays sealed.
    let played = data.join("played");
    shards.extend(folder::confirm(&played, &os_build()?, version)?);
    let device = hn_metal::device()?;
    let archive = keep(Archive::open_all(&device, shards)?);
    archive.require_all();
    let count = archive.entries().count();
    note!("{game}: {count} archived entries, 0 missing");
    if !ce && campaign {
        let cache = hn_h2::shaders::Cache::read(&read(&build.join("h2/permutations.json"))?)?;
        let spec = hn_h2::launch_spec(&opts, &settings, 1)?;
        let family = "common_pc_sm50_particles";
        let hull = cache.require(family, &[6, 1, 15]);
        for (mode, key) in [(0, &[5, 1, 2, 15, 17][..]), (1, &[5, 1, 2, 15][..])] {
            let domain = cache.require(family, key);
            if action == "archive" {
                let (desc, _) = hn_h2::particles::archived(hull, domain);
                let kernel = archive
                    .compute(&desc)
                    .ok_or_else(|| HostError("no archived particle kernel".into()))?;
                particle_probe::verify(&device, kernel, mode)?;
                note!("archived particle mode {mode}: 10 analytic inputs verified");
            }
            if spec.lit_particle(archive, hull, domain)?.map(|p| p.1) != Some(mode) {
                return Err(HostError(format!("particle mode {mode} missing")));
            }
        }
        note!("both Halo 2 particle modes resolved (no in-game draw claim)");
    }
    if action == "archive" {
        return Ok(());
    }
    let folders = Folders::open(
        &work.join(format!("private/{game}")),
        &build.join("step0-reference/Library/Halo The Master Chief Collection"),
    )?;
    let variant = opts
        .variant
        .as_ref()
        .map(|name| folders.asset(rules.folder, name))
        .transpose()?;
    let input = Arc::new(Input::new());
    for player in 0..opts.players {
        input.publish(player as usize, Some(PadState::default()));
    }
    load(ce, &folders, input.clone())?;
    note!("loaded all images");
    let bytes = read(&played.join("startup.texts"))?;
    if ce {
        hn_h1::imports::shaders::configure(&bytes)?;
    }
    let texts = TextShaders::read(&bytes)?;
    let done = objc2::rc::autoreleasepool(|_| depth::run(&device, archive, ce))?;
    let copies: Vec<hn_d3d11::uploads::Upload> =
        serde_json::from_slice(&read(&played.join("uploads.json"))?)
            .map_err(|e| HostError(format!("uploads.json: {e}")))?;
    let done = done + hn_d3d11::uploads::replay(&device, &copies)?;
    note!("warm-up complete, {done} operations");
    let queue = device
        .newCommandQueue()
        .ok_or_else(|| HostError("no Metal queue".into()))?;
    let mut setup = Setup::new(queue);
    (setup.width, setup.height) = (table.settings.width, table.settings.height);
    let frames = work.join("frames");
    // A script skips the opening film, and the engine then stands still for some seconds: halfway and near the end.
    let shots: [u64; 2] = match script {
        None => [2000, 4500],
        Some(_) => [seconds * 500, seconds * 1000 - 500],
    };
    let mut album = pictures::Album::new(frames.clone(), shots.map(|ms| ms as u32).to_vec())?;
    let stem = format!("{game}-{map}-{}", std::process::id());
    // A recording is no pass: it may have a slow start.
    let strict = action != "discover";
    let presenter = keep(MetalPresenter::off_screen(setup, move |picture| {
        if let Err(e) = album.see(picture) {
            loud_stop(&e.0);
        }
        let saved = SAVED.load(Acquire);
        if let Some(&ms) = shots.get(saved as usize)
            && picture.info.game_step >= ms
        {
            if strict && saved == 0 && picture.info.game_step >= shots[1] {
                loud_stop("missed the first capture interval");
            }
            let path = frames.join(format!("tick-{ms:04}.png"));
            let target = frames.join(format!("{stem}-{ms}ms.png"));
            if target.exists() {
                loud_stop("a capture with the same name already exists");
            }
            std::fs::rename(path, &target).unwrap_or_else(|e| loud_stop(&e.to_string()));
            let mut pixels = picture
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| [p[0], p[1], p[2]]);
            let first = pixels.next();
            let flat = pixels.all(|p| Some(p) == first);
            FLAT.store(flat.into(), Release);
            let what = if flat {
                ", which is one single colour"
            } else {
                ""
            };
            note!("saved {}{what}", target.display());
            SAVED.fetch_add(1, Release);
        }
        PICTURES.fetch_add(1, Release);
    })?);
    let blanks = (action == "discover")
        .then(|| misses::Blanks::new(&device))
        .transpose()?;
    let record = keep(misses::Record {
        archive,
        dir: draws,
        blanks,
    });
    hn_d3d11::uploads::RECORD.store(action == "discover", Relaxed);
    if action == "discover" {
        texts_asked::install(build.to_owned(), ce);
    }
    let copy = table.clone();
    let (d3d, objects) = on_game_thread(&TURNS, move |_| {
        shader_compiler::install(texts)?;
        output::install(copy.settings.width, copy.settings.height)?;
        graphics(record, presenter, &copy)
    })??;
    note!("graphics ready");
    on_game_thread(&TURNS, move |ctx| -> HostResult<()> {
        // hn-image initializes the PEB for the default slot. Before any game
        // code executes, set ImageBaseAddress to the selected title instead.
        let base = if ce {
            hn_h1::IMAGES[0].base
        } else {
            hn_h2::FILES[0].base
        };
        let teb = hn_abi::thread_environment();
        if teb.is_null() {
            return Err(HostError("no thread environment".into()));
        }
        // SAFETY: hn-image owns the TEB and PEB (environment.rs), with this
        // turn as the sole reader/writer. Guard against any layout change.
        unsafe {
            let peb = teb.add(0x60).cast::<*mut u8>().read();
            if peb.is_null() || peb.add(0x10).cast::<u64>().read() != hn_abi::memory::image_base(0)
            {
                return Err(HostError("unexpected process block".into()));
            }
            peb.add(0x10).cast::<u64>().write(base);
        }
        // SAFETY: each image was verified and loaded, this thread owns a game turn.
        if ce {
            for i in [1, 2, 3, 0] {
                note!("attaching {}", hn_h1::IMAGES[i].path);
                unsafe {
                    hn_win32::start_image(ctx, hn_h1::IMAGES[i].base)?;
                }
            }
        } else {
            unsafe {
                hn_h2::attach(ctx)?;
            }
        }
        Ok(())
    })??;
    note!("attached engine and companions");
    if action == "audit" {
        use std::io::{Read, Write};
        println!("ready {}", std::process::id());
        std::io::stdout()
            .flush()
            .map_err(|e| HostError(e.to_string()))?;
        let mut byte = [0];
        std::io::stdin()
            .read_exact(&mut byte)
            .map_err(|e| HostError(e.to_string()))?;
        return Ok(());
    }
    if action == "attach" {
        return Ok(());
    }
    let parts = Parts {
        turns: &TURNS,
        images: &Loader,
        windows: &Windows,
        graphics: d3d,
        input: keep(input.clone()).as_ref(),
        large_groups: true,
    };
    let text = text::Text::open(&build.join("step0-reference/runs/fix1/Game/drive_c/Couch/Fonts"))?;
    let (number, s) = Session::new(parts, rules, opts, table, folders, objects, text).keep();
    (rules.before_start)(&s.options);
    engine::spawn(&TURNS, move |ctx| {
        if let Err(e) = start(ctx, s, number, ce, settings, variant) {
            s.fail(e);
        }
    })?;
    let mut playback = script
        .map(|script| hn_input::Playback::new(input.clone(), script, players as usize));
    let mut active = None;
    let mut first = 0;
    let mut first_read = 0;
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(55 + seconds) {
        std::thread::sleep(Duration::from_millis(5));
        if s.has_ended() {
            return Err(HostError(format!("early exit {:?}", s.state())));
        }
        if !s.loaded.load(Acquire) {
            if active.is_some() {
                return Err(HostError("map left active play before five seconds".into()));
            }
            continue;
        }
        let at = active.get_or_insert_with(|| {
            note!("playing {game} map {map}");
            first = PICTURES.load(Acquire);
            first_read = s.players[0].reads.load(Relaxed);
            Instant::now()
        });
        let ms = at.elapsed().as_millis() as u64;
        ELAPSED_MS.store(ms, Release);
        if let Some(playback) = &mut playback {
            playback.set_tick((ms * 60 / 1000) as u32);
        } else {
        input.publish(
            0,
            Some(PadState {
                left_y: 12000,
                buttons: if campaign && (2500..2700).contains(&ms) {
                    0x20
                } else {
                    0
                },
                ..Default::default()
            }),
        );
        }
        if ms >= seconds * 1000 {
            let pictures = PICTURES.load(Acquire) - first;
            let reads = s.players[0].reads.load(Relaxed).saturating_sub(first_read);
            let saved = SAVED.load(Acquire);
            if pictures < 2 || reads == 0 || saved != 2 || presenter.counts().gpu_errors != 0 {
                return Err(HostError(format!(
                    "incomplete gameplay: {pictures} pictures, {saved} captures, {reads} input reads, {} graphics errors",
                    presenter.counts().gpu_errors
                )));
            }
            note!("{game} map {map}: {ms} ms in play, {pictures} pictures, 0 graphics errors");
            if action == "discover" {
                // The kinds of copy this map made, for the warm-up before the menu.
                let dir = work.join("uploads").join(game);
                let file = dir.join(format!("{map}-{players}-{}.json", std::process::id()));
                let all = serde_json::to_vec(&hn_d3d11::uploads::seen());
                std::fs::create_dir_all(&dir)
                    .and_then(|()| std::fs::write(&file, all?))
                    .map_err(|e| HostError(format!("{}: {e}", file.display())))?;
            }
            let left_out = record.blanks.as_ref().map_or(0, misses::Blanks::count)
                + texts_asked::COUNT.load(Relaxed);
            if left_out != 0 {
                hn_abi::stop(
                    71,
                    &format!("recording only, {left_out} draws and shader texts left out"),
                );
            }
            // A picture without anything in it proves no drawing.
            if FLAT.load(Acquire) != 0 {
                return Err(HostError("the last picture shows nothing".into()));
            }
            return Ok(());
        }
    }
    // What was on screen when it got stuck, twice.
    for ms in shots {
        ELAPSED_MS.store(ms, Release);
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(HostError(format!(
        "timeout {:?}, {} pictures",
        s.state(),
        PICTURES.load(Acquire)
    )))
}
