//! What is true of only one of the seven games: its files, its Windows functions, where its count of steps is, and what
//! Direct3D has to do more. `play.rs` does the rest the same way for all.
//!
//! All engines are in this one program, each behind its own table of functions. A match loads one of them, and every
//! match is a process of its own, so two never meet.
use crate::{
    TURNS, classic, copies, limiter,
    odst_reach::{clock_loops, direct3d, old_sound},
    options::Options,
};
use hn_abi::{
    GuestCtx, HostError, HostFunction, HostResult, ImageLoader,
    image::ConvertedImage,
    memory::{MemoryRange, image_base},
    pipeline::Shortcuts,
    services::{AudioOutput, GraphicsObjects},
};
use hn_audio::AudioServices;
use hn_image::Loader;
use hn_mcc::{ClassicLauncher, EngineRules};
use hn_metal::{
    archive::Archive,
    gpu::Gpu,
    shapes::ShapeList,
    warmup::{self, Sheet, Solid},
};
use hn_win32::{Windows, start_image};
use std::path::{Path, PathBuf};

/// The converted engine and its companions, in the order of [`Game::verify`].
type Images = Vec<&'static ConvertedImage>;

/// How the number of finished steps is found.
#[derive(Clone, Copy)]
pub enum Steps {
    /// In the engine's data for a thread.
    Engine(unsafe fn(*const u8) -> Option<u32>),
    /// Halo CE and Halo 2: nobody has looked for the place yet. 60 for each second of play, by the clock on the wall.
    Clock,
}

/// What binding the engine's images needs.
pub struct Bind<'a> {
    pub paths: &'a [PathBuf],
    pub images: Images,
    pub services: AudioServices,
    pub output: AudioOutput,
    /// The collection.
    pub root: &'a Path,
}

pub struct Game {
    /// The engine's folder in the collection, and the word for it everywhere in this app.
    pub id: &'static str,
    pub rules: &'static EngineRules,
    pub verify: fn(&Path) -> HostResult<Vec<PathBuf>>,
    images: fn() -> Option<Images>,
    /// Places of the images in memory, as in `verify`.
    slots: &'static [u32],
    /// Windows functions of its own, before everybody else's.
    pub provide: fn(),
    /// Frame-limiter `QueryPerformanceCounter` spin loop to yield in, if the engine has one.
    pub limiter: Option<limiter::Loop>,
    /// After the sound is there and before the images are.
    pub sound: fn(AudioServices),
    /// Below the collection: the folder that a sound companion makes for its settings.
    pub sound_settings: Option<&'static str>,
    bind: fn(&Game, Bind) -> HostResult<MemoryRange>,
    attach: fn(&Game, *mut GuestCtx) -> HostResult<()>,
    /// Once the engine is loaded.
    pub loaded: fn(&Options),
    pub steps: Steps,
    /// The app version its pipelines are stamped with.
    pub stamped: &'static str,
    /// The texts of its shaders, below its pipelines.
    pub texts: &'static str,
    pub warm: fn(&Archive, &Path) -> HostResult<usize>,
    /// Once Direct3D's objects are made, with the turn.
    pub adapt: fn(&GraphicsObjects) -> HostResult<()>,
    pub classic: Option<ClassicLauncher>,
    /// Direct3D gets a thread of its own ([`crate::apart`]): for the engines that miss 120 pictures a second without it.
    pub graphics_thread: bool,
    pub shortcuts: &'static Shortcuts,
}

impl Game {
    /// Is its engine in this program?
    pub fn is_linked(&self) -> bool {
        (self.images)().is_some()
    }
    pub fn images(&self) -> HostResult<Images> {
        (self.images)().ok_or_else(|| {
            HostError(format!(
                "this build has no {} in it; see crates/hn-app/build.rs",
                self.id
            ))
        })
    }
    pub fn bind(&self, b: Bind) -> HostResult<MemoryRange> {
        (self.bind)(self, b)
    }
    /// The images' own start-up code. What Windows does when it loads them.
    pub fn attach(&self, ctx: *mut GuestCtx) -> HostResult<()> {
        (self.attach)(self, ctx)
    }
}

/// In the order of the menu.
pub static ALL: [Game; 7] = [HALO1, HALO2, GROUNDHOG, HALO3, ODST, REACH, HALO4];

pub fn by_id(id: &str) -> HostResult<&'static Game> {
    ALL.iter()
        .find(|g| g.id == id)
        .ok_or_else(|| HostError(format!("no game is called {id:?}")))
}

/// Links an engine if build.rs was given it (`hn_has`), and gives its images.
macro_rules! images {
    ($name:ident, $has:literal, $($image:ident),+) => {
        #[cfg(hn_has = $has)]
        fn $name() -> Option<Images> {
            unsafe extern "C" { $(static $image: ConvertedImage;)+ }
            // SAFETY: constants of the converted files.
            Some(unsafe { vec![$(&$image),+] })
        }
        #[cfg(not(hn_has = $has))]
        fn $name() -> Option<Images> {
            None
        }
    };
}
images!(
    halo3,
    "halo3",
    hn_converted_halo3,
    hn_converted_bink2w64,
    hn_converted_l360,
    hn_converted_q10,
    hn_converted_waveshell_xbox,
    hn_converted_waveslibdll
);
images!(
    odst,
    "halo3odst",
    hn_converted_halo3odst,
    hn_converted_bink2w64,
    hn_converted_l360,
    hn_converted_q10,
    hn_converted_waveshell_xbox,
    hn_converted_waveslibdll
);
images!(
    reach,
    "haloreach",
    hn_converted_haloreach,
    hn_converted_bink2w64,
    hn_converted_l360,
    hn_converted_q10,
    hn_converted_waveshell_xbox,
    hn_converted_waveslibdll
);
images!(halo4, "halo4", hn_converted_halo4, hn_converted_bink2w64);
images!(
    groundhog,
    "groundhog",
    hn_converted_groundhog,
    hn_converted_bink2w64
);
images!(
    halo1,
    "halo1",
    hn_converted_halo1,
    hn_converted_bink2w64,
    hn_converted_fmodex64,
    hn_converted_fmod_event_net64
);
images!(
    halo2,
    "halo2",
    hn_converted_halo2,
    hn_converted_bink2w64,
    hn_converted_mopp,
    hn_converted_mss64,
    hn_converted_mss64dsp_flt
);

// --- the five that start in the same way ---

/// Companions first: the engine's imports go to an image that is there.
fn bind(game: &Game, b: Bind) -> HostResult<MemoryRange> {
    let mut engine = None;
    for ((image, path), &slot) in b.images.iter().zip(b.paths).zip(game.slots).rev() {
        if image.base != image_base(slot) {
            return Err(HostError(format!(
                "{} was converted for another place",
                path.display()
            )));
        }
        engine = Some(Loader.load(image, path, &Windows)?);
    }
    engine.ok_or_else(|| HostError("no engine".into()))
}
fn attach(game: &Game, ctx: *mut GuestCtx) -> HostResult<()> {
    for &slot in game.slots.iter().rev() {
        // SAFETY: the registers of this new game thread, which holds the turn.
        unsafe { start_image(ctx, image_base(slot)) }?;
    }
    Ok(())
}

/// Everything Apple's driver has to make for itself, before any game code runs. `more`: the game's own textures.
fn warm(archive: &Archive, more: impl Fn(&Gpu) -> Result<usize, String>) -> HostResult<usize> {
    let shapes = ShapeList::for_packages(archive.packages()).map_err(HostError)?;
    let gpu = Gpu::new(hn_metal::device().map_err(HostError)?, shapes).map_err(HostError)?;
    objc2::rc::autoreleasepool(|_| Ok(warmup::run(&gpu)? + more(&gpu)?)).map_err(HostError)
}

const HALO3: Game = Game {
    id: "halo3",
    rules: &hn_h3::RULES,
    verify: hn_h3::files::verify_all,
    images: halo3,
    slots: &[0, 1, 2, 3, 4, 5],
    provide: || {},
    limiter: None,
    sound: |_| {},
    sound_settings: Some(hn_h3::files::SOUND_SETTINGS),
    bind,
    attach,
    loaded: |o| hn_mcc::frame_time::install(&TURNS, o.window),
    steps: Steps::Engine(hn_h3::clock::finished_steps),
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "startup.texts",
    warm: |archive, _| {
        let sheets: Vec<Sheet> = hn_h3::uploads::ALL_MAPS
            .iter()
            .map(|&(format, kind, width, height, levels, slices)| {
                let (solid, slices) = match kind {
                    0 => (Solid::Flat, slices),
                    1 => (Solid::Cube, slices),
                    2 => (Solid::Array, slices),
                    _ => (Solid::Deep(slices), 1),
                };
                Sheet {
                    format,
                    solid,
                    width,
                    height,
                    levels,
                    slices,
                }
            })
            .collect();
        warm(archive, |gpu| {
            Ok(warmup::readbacks(gpu, &[(115, 1, 1)])? + warmup::sheets(gpu, &sheets)?)
        })
    },
    adapt: |_| Ok(()),
    classic: None,
    graphics_thread: true,
    shortcuts: &hn_h3::shortcuts::SHORTCUTS,
};

// --- ODST and Reach ---

/// Only what hn-win32 does not have itself; exceptions and setjmp are hn-eh's in every case.
fn provide_missing(functions: fn(&[HostFunction]) -> Vec<HostFunction>) {
    let there = hn_win32::all_functions();
    let mut own = functions(&there);
    own.retain(|f| {
        !there
            .iter()
            .any(|t| t.finished && t.name == f.name && t.dll.eq_ignore_ascii_case(f.dll))
    });
    hn_win32::provide(&own);
    old_sound::provide(&there);
    clock_loops::provide(&there);
}
/// They ask how large the screen is, and draw no larger than that.
fn tell_size(o: &Options) {
    let s = &o.table.settings;
    hn_win32::user32::set_window(Some(hn_win32::user32::Window {
        width: s.width as i32,
        height: s.height as i32,
        visible: true,
        focused: true,
        pointer: (0, 0),
    }));
}
/// `PLACE`: of the clock's address in the engine's data for a thread, from the engine's own "how many steps"
/// (`halo3odst.dll` 10eb46, `haloreach.dll` 5c416). The finished steps are 12 bytes into the clock.
///
/// # Safety
/// `block` is the engine's data for this thread, and the thread holds the turn.
unsafe fn steps_at<const PLACE: usize>(block: *const u8) -> Option<u32> {
    // SAFETY: the caller's promise; the clock lives as long as the engine shows its address there.
    unsafe {
        let clock = block.add(PLACE).cast::<*const u8>().read();
        (!clock.is_null()).then(|| clock.add(0xc).cast::<u32>().read_unaligned())
    }
}
fn provide_limiter(id: &str) {
    let game = by_id(id).unwrap_or_else(|e| hn_abi::loud_stop(&format!("provide_limiter: {e}")));
    let of = game
        .limiter
        .unwrap_or_else(|| hn_abi::loud_stop(&format!("{id} has no frame-limiter loop")));
    limiter::provide(&hn_win32::all_functions(), of);
}
fn warm_listed(archive: &Archive, list: &str) -> HostResult<usize> {
    let uploads = copies::read_uploads(list)?;
    warm(archive, |gpu| warmup::uploads(gpu, &uploads))
}

const ODST: Game = Game {
    id: "halo3odst",
    rules: &hn_odst::RULES,
    verify: hn_odst::files::verify_all,
    images: odst,
    slots: &[hn_odst::files::ENGINE_SLOT, 1, 2, 3, 4, 5],
    provide: || {
        provide_missing(hn_odst::imports::table);
        provide_limiter("halo3odst");
    },
    limiter: Some(limiter::ODST),
    sound: |_| {},
    sound_settings: Some(r"halo3odst\waves\Plug-In Settings\"),
    bind,
    attach,
    loaded: |o| {
        tell_size(o);
        hn_mcc::frame_time::install(&TURNS, o.window);
    },
    steps: Steps::Engine(steps_at::<0xc8>),
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "startup.texts",
    warm: |archive, _| warm_listed(archive, hn_odst::UPLOADS),
    adapt: |objects| {
        direct3d::add(objects, false);
        Ok(())
    },
    classic: None,
    graphics_thread: false,
    shortcuts: &hn_h3::shortcuts::SHORTCUTS,
};
const REACH: Game = Game {
    id: "haloreach",
    rules: &hn_reach::RULES,
    verify: hn_reach::files::verify_all,
    images: reach,
    slots: &[hn_reach::files::ENGINE_SLOT, 1, 2, 3, 4, 5],
    provide: || {
        provide_missing(hn_reach::imports::table);
        provide_limiter("haloreach");
    },
    limiter: Some(limiter::REACH),
    sound: |_| {},
    sound_settings: Some(r"haloreach\waves\Plug-In Settings\"),
    bind,
    attach,
    loaded: |o| {
        tell_size(o);
        hn_mcc::frame_time::install(&TURNS, o.window);
    },
    steps: Steps::Engine(steps_at::<0xa0>),
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "startup.texts",
    warm: |archive, _| warm_listed(archive, hn_reach::UPLOADS),
    adapt: |objects| {
        // It insists on Direct3D 11.1.
        direct3d::add(objects, true);
        Ok(())
    },
    classic: None,
    graphics_thread: true,
    shortcuts: &hn_h3::shortcuts::SHORTCUTS,
};

// --- Halo 4 and Halo 2 Anniversary's multiplayer ---

fn warm_h4(archive: &Archive, folder: &Path) -> HostResult<usize> {
    let known = copies::known_uploads(&folder.join("uploads.list"))?;
    let exact = copies::exact_copies(&folder.join("copies.json"))?;
    let done = warm(archive, |gpu| warmup::uploads(gpu, &known))?;
    let device = hn_metal::device().map_err(HostError)?;
    Ok(done + hn_d3d11::uploads::replay(&device, &exact).map_err(HostError)?)
}
fn adapt_h4(objects: &GraphicsObjects) -> HostResult<()> {
    // SAFETY: just made, with the turn; the engine has not started.
    unsafe { hn_h4::direct3d11_1::install(&Loader, &Windows, objects) }
}

const HALO4: Game = Game {
    id: "halo4",
    rules: &hn_h4::RULES,
    verify: hn_h4::files::verify_all,
    images: halo4,
    slots: &[0, 1],
    provide: || {
        hn_h4::shims::install();
        provide_limiter("halo4");
    },
    limiter: Some(limiter::HALO4),
    sound: hn_h4::xaudio27::install,
    sound_settings: None,
    bind,
    attach,
    loaded: |o| hn_mcc::frame_time::install(&TURNS, o.window),
    steps: Steps::Engine(hn_h4::clock::finished_steps),
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "startup.texts",
    warm: warm_h4,
    adapt: adapt_h4,
    classic: None,
    graphics_thread: true,
    shortcuts: &hn_h4::shortcuts::SHORTCUTS,
};
const GROUNDHOG: Game = Game {
    id: "groundhog",
    rules: &hn_groundhog::RULES,
    verify: hn_groundhog::files::verify_all,
    images: groundhog,
    slots: &[0, 1],
    provide: || {
        hn_groundhog::install();
        provide_limiter("groundhog");
    },
    limiter: Some(limiter::GROUNDHOG),
    sound: hn_h4::xaudio27::install,
    sound_settings: None,
    bind,
    attach,
    loaded: |o| hn_mcc::frame_time::install(&TURNS, o.window),
    steps: Steps::Engine(hn_groundhog::clock::finished_steps),
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "startup.texts",
    warm: warm_h4,
    adapt: adapt_h4,
    classic: None,
    graphics_thread: true,
    shortcuts: &hn_groundhog::shortcuts::SHORTCUTS,
};

// --- Halo CE and Halo 2 ---

const HALO1: Game = Game {
    id: "halo1",
    rules: &hn_h1::RULES,
    verify: hn_h1::verify_all,
    images: halo1,
    slots: &[11, 1, 12, 13],
    // Bink asks after a film, as in ODST and Reach.
    provide: || {
        let there = hn_win32::all_functions();
        old_sound::provide(&there);
        hn_h1::loaded::provide(&there);
    },
    limiter: None,
    sound: |_| {},
    sound_settings: None,
    bind: |_, b| classic::bind_ce(b),
    attach: |_, ctx| classic::attach_ce(ctx),
    loaded: |_| {},
    steps: Steps::Clock,
    stamped: "h1-ce",
    texts: "played/startup.texts",
    warm: |archive, folder| classic::warm(archive, folder, true),
    adapt: |_| Ok(()),
    classic: Some(hn_h1::mcc_host::launcher),
    graphics_thread: false,
    shortcuts: &Shortcuts::NONE,
};
const HALO2: Game = Game {
    id: "halo2",
    rules: &hn_h2::RULES,
    verify: hn_h2::verify,
    images: halo2,
    slots: &[10, 1, 14, 15, 16],
    // Bink asks after a film, as in ODST and Reach.
    provide: || {
        old_sound::provide(&hn_win32::all_functions());
        // The others get this with their drawing thread (`apart::start`), which Halo 2 does not have.
        hn_mcc::off_turn::install(hn_turn::outside);
    },
    limiter: None,
    sound: |_| {},
    sound_settings: None,
    bind: |_, b| classic::bind_h2(b),
    attach: |_, ctx| classic::attach_h2(ctx),
    loaded: |_| {},
    steps: Steps::Clock,
    stamped: env!("CARGO_PKG_VERSION"),
    texts: "played/startup.texts",
    warm: |archive, folder| classic::warm(archive, folder, false),
    adapt: |_| Ok(()),
    classic: Some(hn_h2::mcc_host::launcher),
    graphics_thread: false,
    shortcuts: &Shortcuts::NONE,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_games_each_with_its_own_name_and_rules() {
        for game in &ALL {
            assert_eq!(game.id, game.rules.folder);
            assert_eq!(game.classic.is_some(), game.rules.classic, "{}", game.id);
            assert!(std::ptr::eq(by_id(game.id).unwrap(), game));
            assert!(hn_menu::ENGINES.contains(&game.id));
        }
        assert_eq!(hn_menu::ENGINES.len(), ALL.len());
        assert!(by_id("halo5").is_err());
    }

    #[test]
    fn four_can_play_every_campaign() {
        for game in ALL.iter().filter(|g| g.id != "groundhog") {
            assert_eq!(game.rules.mode(1).unwrap().most, 4, "{}", game.id);
        }
    }

    /// The menu offers Forge and custom games to a single player as well.
    #[test]
    fn one_can_play_every_mode_alone() {
        for game in &ALL {
            for mode in game.rules.modes {
                assert_eq!(mode.fewest, 1, "{} mode {}", game.id, mode.mode);
            }
        }
    }

    #[test]
    fn only_the_engines_that_need_it_get_a_thread_for_direct3d() {
        for game in &ALL {
            let needs = ["halo3", "haloreach", "halo4", "groundhog"].contains(&game.id);
            assert_eq!(game.graphics_thread, needs, "{}", game.id);
            // Halo CE and Halo 2 call Direct3D with registers of their own, and never through this queue.
            assert!(!(game.graphics_thread && game.classic.is_some()));
        }
    }

    #[test]
    fn each_game_has_its_explicit_limiter_shortcuts_and_direct3d_config() {
        let expected: [(&str, Option<limiter::Loop>, &Shortcuts, bool); 7] = [
            ("halo1", None, &Shortcuts::NONE, false),
            ("halo2", None, &Shortcuts::NONE, false),
            (
                "groundhog",
                Some(limiter::GROUNDHOG),
                &hn_groundhog::shortcuts::SHORTCUTS,
                true,
            ),
            ("halo3", None, &hn_h3::shortcuts::SHORTCUTS, true),
            (
                "halo3odst",
                Some(limiter::ODST),
                &hn_h3::shortcuts::SHORTCUTS,
                false,
            ),
            (
                "haloreach",
                Some(limiter::REACH),
                &hn_h3::shortcuts::SHORTCUTS,
                true,
            ),
            (
                "halo4",
                Some(limiter::HALO4),
                &hn_h4::shortcuts::SHORTCUTS,
                true,
            ),
        ];
        assert_eq!(ALL.len(), expected.len());
        for (game, (id, limiter, shortcuts, graphics_thread)) in ALL.iter().zip(expected) {
            assert_eq!(game.id, id);
            assert_eq!(game.limiter, limiter, "{id}");
            assert_eq!(
                (
                    game.shortcuts.stamps,
                    game.shortcuts.particles,
                    game.shortcuts.blurs
                ),
                (shortcuts.stamps, shortcuts.particles, shortcuts.blurs),
                "{id}"
            );
            assert_eq!(game.graphics_thread, graphics_thread, "{id}");
        }
    }
}
