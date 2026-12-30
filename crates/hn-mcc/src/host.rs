//! One match after another: [`MccHost`] on a thread of its own, which does what the main thread of today's host does.
use crate::{
    EngineRules, Folders, Table, callbacks,
    engine::{Engine, Object, Verb, spawn},
    options::{self, Assets, BLOCK_SIZE, Extra, PROFILE_SIZE},
    session::{Fixed, Parts, Session, lock},
    text::Text,
};
use hn_abi::{
    GuestCtx, HostError, HostResult, ImageLoader, MccHost, call_guest, loud_stop,
    memory::{MemoryRange, Protection},
    services::{GraphicsObjects, MatchOptions, MatchState, blocking},
};
use std::{
    path::PathBuf,
    sync::{Mutex, atomic::Ordering::*},
    time::{Duration, Instant},
};

/// The reason in [`MatchState::Ended`] when it is ours and not the engine's.
pub const NOT_STARTED: i32 = -1;

/// What became of a Forge layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveResult {
    /// Its name, for [`MatchOptions::layout`].
    Saved(String),
    Failed(String),
    /// The map was still loading, or already closing.
    NotPlaying,
    /// The engine did not answer in 7.5 seconds.
    TooSlow,
}

/// What the start of a Halo CE or Halo 2 match gets. They take the same block and host, but want functions of their own
/// in the host's table and other calls to the engine: `hn-h1` and `hn-h2` do that.
pub struct ClassicStart<'a> {
    /// The registers of this new game thread, which holds the turn.
    pub ctx: *mut GuestCtx,
    pub images: &'static dyn ImageLoader,
    pub graphics: GraphicsObjects,
    pub options: &'a MatchOptions,
    pub table: &'a Table,
    pub seed: u64,
    /// The rule file.
    pub variant: Option<&'a [u8]>,
    /// The host object, laid out. Its table can still be changed.
    pub host: u64,
    /// [`BLOCK_SIZE`] bytes of zeroes.
    pub block: *mut u8,
    /// Room for four settings of a controller, 66 bytes each.
    pub maps: u64,
    /// Puts the skulls and a saved game into the block, once the rule file is in it.
    pub extra: &'a dyn Fn(*mut u8) -> HostResult<()>,
}

/// A classic match that runs.
pub struct ClassicMatch {
    pub engine: u64,
    pub first_thread: u64,
    /// Called every few milliseconds, with the turn.
    pub tick: fn(),
    /// The first thread only starts another one. The match is over when the engine says so.
    pub ends_by_word: bool,
}
pub type ClassicLauncher = fn(ClassicStart<'_>) -> HostResult<ClassicMatch>;

pub struct Mcc {
    parts: Parts,
    rules: &'static EngineRules,
    /// The loaded engine.
    engine: MemoryRange,
    folders: Folders,
    /// Holds the four fonts.
    fonts: PathBuf,
    table: Mutex<Table>,
    extra: Mutex<Extra>,
    current: Mutex<Option<&'static Session>>,
    classic: Option<ClassicLauncher>,
}

impl Mcc {
    /// `engine` is where the engine was loaded. Its start-up code has run.
    pub fn new(
        parts: Parts,
        rules: &'static EngineRules,
        engine: MemoryRange,
        folders: Folders,
        fonts: PathBuf,
    ) -> Self {
        Self {
            parts,
            rules,
            engine,
            folders,
            fonts,
            table: Mutex::default(),
            extra: Mutex::default(),
            current: Mutex::default(),
            classic: None,
        }
    }

    /// For Halo CE and Halo 2, which do not start without it.
    pub fn with_classic(self, launcher: ClassicLauncher) -> Self {
        Self {
            classic: Some(launcher),
            ..self
        }
    }

    /// Teams, picture and sound of the matches started from now on.
    pub fn set_table(&self, table: Table) {
        *lock(&self.table) = table;
    }

    /// Skulls, a saved game or a film, for the matches started from now on.
    pub fn set_extra(&self, extra: Extra) {
        *lock(&self.extra) = extra;
    }

    /// The newest saved game the engine has handed over since the last call.
    pub fn take_saved_game(&self) -> Option<Vec<u8>> {
        lock(&self.session()?.saved_game).take()
    }

    fn session(&self) -> Option<&'static Session> {
        *lock(&self.current)
    }

    /// Pictures the engine has finished in this match.
    pub fn frames(&self) -> u64 {
        self.session().map_or(0, |s| s.frames.load(Relaxed))
    }

    /// Has a player pressed the menu button since the last call?
    pub fn take_menu_press(&self) -> bool {
        self.session()
            .is_some_and(|s| s.menu_pressed.swap(false, AcqRel))
    }

    /// For the checks: the engine makes a checkpoint now, wherever the players stand.
    pub fn make_checkpoint(&self) {
        if let Some(s) = self.session() {
            s.checkpoint.store(true, Release);
            s.signal_control();
        }
    }

    /// Saves the Forge layout as it is now. `None` if there is none, or one is being saved.
    pub fn save_layout(&self) -> Option<u32> {
        let s = self.session()?;
        let id = s.request_save()?;
        s.signal_control();
        Some(id)
    }

    /// What became of the last [`save_layout`](Self::save_layout), once.
    pub fn take_save_result(&self) -> Option<(u32, SaveResult)> {
        self.session()?.take_save_result()
    }

    /// The last match did not end in time and its engine is still there. Another match needs a new start of the program.
    pub fn needs_restart(&self) -> bool {
        self.session().is_some_and(|s| s.retire.load(Acquire))
    }
}

impl MccHost for Mcc {
    fn start(&self, options: &MatchOptions, graphics: GraphicsObjects) -> HostResult<()> {
        let table = lock(&self.table).clone();
        options::check(self.rules, options, &table)?;
        if self.rules.classic != self.classic.is_some() {
            return Err(HostError(
                "Halo CE and Halo 2, and only they, need their own way to start".into(),
            ));
        }
        if options.mode == 1
            && options.players > self.rules.campaign_group
            && !self.parts.large_groups
        {
            return Err(HostError(format!(
                "the campaign takes {} players until the engine is built with the change for more",
                self.rules.campaign_group
            )));
        }
        let extra = lock(&self.extra).clone();
        if extra.saved_game.is_some() && (options.mode != 1 || extra.film.is_some()) {
            return Err(HostError("a saved game belongs to the campaign".into()));
        }
        let assets = Assets::read(self.rules, options, &self.folders)?;
        let text = Text::open(&self.fonts)?;

        // Held until the thread runs, so that two calls cannot both start a match.
        let mut current = lock(&self.current);
        if let Some(last) = *current {
            if last.retire.load(Acquire) {
                return Err(HostError(
                    "the last match did not end; the program has to start again".into(),
                ));
            }
            if !last.has_ended() {
                return Err(HostError("a match is running".into()));
            }
        }
        let (number, session) = Session::new(
            self.parts,
            self.rules,
            options.clone(),
            table,
            self.folders.clone(),
            graphics,
            text,
        )
        .keep();
        (self.rules.before_start)(options);
        if let Some(saved) = &extra.saved_game {
            hn_coop::goes_on(options, saved);
        }
        let base = self.engine.address;
        let classic = self.classic;
        spawn(self.parts.turns, move |ctx| {
            match play(ctx, base, number, session, &assets, &extra, classic) {
                Ok((reason, message)) => session.end(reason, message),
                Err(e) => session.fail(e),
            }
        })
        .inspect_err(|e| session.fail(e.clone()))?;
        *current = Some(session);
        Ok(())
    }

    fn state(&self) -> MatchState {
        self.session().map_or_else(
            || MatchState::Ended {
                reason: NOT_STARTED,
                message: "no match yet".into(),
            },
            Session::state,
        )
    }

    fn set_paused(&self, paused: bool) {
        if let Some(s) = self.session()
            && s.pause.swap(paused, AcqRel) != paused
        {
            s.signal_control();
        }
    }

    fn request_exit(&self) {
        if let Some(s) = self.session() {
            s.leave.store(true, Release);
            s.signal_control();
        }
    }
}

/// Game memory of this size, zeroed. Never given back: the engine keeps these addresses.
fn memory(s: &Session, size: usize) -> HostResult<u64> {
    let range = s
        .parts
        .windows
        .allocate(None, size as u64, Protection::ReadWrite)?;
    Ok(range.address)
}

/// Puts what a match goes on from into the block.
///
/// # Safety
/// `block` has [`BLOCK_SIZE`] bytes that nobody else uses.
unsafe fn add(s: &Session, block: *mut u8, extra: &Extra) -> HostResult<()> {
    let keep = |bytes: &[u8]| -> HostResult<u64> {
        let at = memory(s, bytes.len())?;
        // SAFETY: new memory of this size.
        unsafe { (at as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        Ok(at)
    };
    // SAFETY, for all: places inside the block.
    let set = |at: usize, value: u64| unsafe { block.add(at).cast::<u64>().write_unaligned(value) };
    if extra.skulls != 0 {
        set(options::SKULLS, extra.skulls);
        note!("skulls {:#x}", extra.skulls);
    }
    if let Some(game) = &extra.saved_game {
        set(options::SAVED_GAME_SIZE, game.len() as u64);
        set(options::SAVED_GAME, keep(game)?);
        note!("going on from a saved game of {} bytes", game.len());
    }
    if let Some(film) = &extra.film {
        let mut path = film.clone().into_bytes();
        path.push(0);
        set(options::FILM, keep(&path)?);
        note!("film {film}");
    }
    Ok(())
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

/// The number the engine starts its chances from, and the name of the match.
fn seed_and_guid(seed: Option<u64>) -> (u64, u128) {
    if let Some(seed) = seed {
        return (seed, u128::from(seed) << 64 | 0x8000_0000_0000_0001);
    }
    let mut random = [0u8; 16];
    let mut clock = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: room for that many bytes, and for the time.
    unsafe {
        libc::arc4random_buf(random.as_mut_ptr().cast(), random.len());
        libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut clock);
    }
    let milliseconds = clock.tv_sec as u64 * 1000 + clock.tv_nsec as u64 / 1_000_000;
    // Version 4, as Windows makes them.
    let guid = u128::from_be_bytes(random) & !(0xf << 76 | 0xc << 60) | 4 << 76 | 8 << 60;
    (milliseconds | 1, guid)
}

/// Waits for an engine thread through Windows' own function, which gives up the turn. Has it ended?
struct EngineThread<'a> {
    ctx: *mut GuestCtx,
    s: &'a Session,
    handle: u64,
    wait: hn_abi::GuestFn,
    close: hn_abi::GuestFn,
    control: u64,
}
impl Drop for EngineThread<'_> {
    fn drop(&mut self) {
        lock(&self.s.control_event).take();
        // SAFETY: the host still owns the turn and these handles.
        unsafe {
            if self.control != 0 {
                call_guest(self.ctx, self.close, &[self.control]);
            }
            call_guest(self.ctx, self.close, &[self.handle]);
        }
    }
}
impl<'a> EngineThread<'a> {
    fn new(ctx: *mut GuestCtx, s: &'a Session, handle: u64) -> HostResult<Self> {
        let get = |name: &str| {
            s.parts
                .windows
                .function("KERNEL32.dll", name)
                .map(|f| f.call)
                .ok_or_else(|| HostError(format!("no {name}")))
        };
        let close = get("CloseHandle")?;
        let mut thread = Self {
            ctx,
            s,
            handle,
            close,
            wait: close,
            control: 0,
        };
        if s.rules.classic {
            thread.wait = get("WaitForSingleObject")?;
        } else {
            thread.wait = get("WaitForMultipleObjects")?;
            let set = get("SetEvent")?;
            let create = get("CreateEventW")?;
            // Auto reset. Initially signalled to pick up any requests made
            // before this thread registered its event.
            thread.control = unsafe { call_guest(ctx, create, &[0, 0, 1, 0]) };
            if thread.control == 0 {
                return Err(HostError("could not create the match control event".into()));
            }
            *lock(&s.control_event) = Some((thread.control, set));
        }
        Ok(thread)
    }

    fn ended_within(&self, milliseconds: u64) -> HostResult<bool> {
        let handles = [self.handle, self.control];
        // SAFETY: the host holds the turn and both handles stay live through the wait.
        let result = unsafe {
            if self.control == 0 {
                call_guest(self.ctx, self.wait, &[self.handle, milliseconds])
            } else {
                call_guest(
                    self.ctx,
                    self.wait,
                    &[2, handles.as_ptr() as u64, 0, milliseconds],
                )
            }
        };
        match result as u32 {
            0 => Ok(true),
            1 | 0x102 => Ok(false),
            other => Err(HostError(format!(
                "waiting for the engine failed ({other:#x}), {} pictures so far",
                self.s.frames.load(Relaxed)
            ))),
        }
    }
}

/// The whole match. Gives the engine's reason for its end and its words.
fn play(
    ctx: *mut GuestCtx,
    base: u64,
    number: u64,
    s: &'static Session,
    assets: &Assets,
    extra: &Extra,
    classic: Option<ClassicLauncher>,
) -> HostResult<(i32, String)> {
    let (seed, guid) = seed_and_guid(s.options.seed);
    let host = set_up(s, number, guid)?;
    // SAFETY: the registers of this new game thread, which holds the turn, and a loaded engine.
    let engine = unsafe { Engine::new(ctx, s.parts.images, base) };

    let block = memory(s, BLOCK_SIZE)? as *mut u8;
    if let Some(launch) = classic {
        let started = launch(ClassicStart {
            ctx,
            images: s.parts.images,
            graphics: s.graphics,
            options: &s.options,
            table: &s.table,
            seed,
            variant: assets.variant(),
            host,
            block,
            maps: memory(s, 4 * 66)?,
            // SAFETY: the same block, which the engine does not know yet.
            extra: &|block| unsafe { add(s, block, extra) },
        })?;
        note!("the engine runs");
        let thread = EngineThread::new(ctx, s, started.first_thread)?;
        let ways = Ways {
            tick: started.tick,
            ends_by_word: started.ends_by_word,
        };
        return watch(s, engine.object(started.engine), &thread, &ways);
    }
    let access = engine.data_access()?;
    // SAFETY: new memory of this size, at the start of a page.
    let forge =
        unsafe { options::write(block, s.rules, &s.options, &s.table, seed, assets, access) }?;
    s.forge.store(forge, Release);
    // SAFETY: the same block, which the engine does not know yet.
    unsafe { add(s, block, extra) }?;

    let game = engine.game_engine()?;
    let g = s.graphics;
    game.bind_graphics(g.device, g.context, g.swap_chain);
    let handle = game.start(host, block);
    if handle == 0 || handle == u64::MAX {
        return Err(HostError("the engine did not start its thread".into()));
    }
    note!("the engine runs");
    let thread = EngineThread::new(ctx, s, handle)?;
    let ways = Ways {
        tick: || {},
        ends_by_word: false,
    };
    watch(s, game, &thread, &ways)
}

/// What a classic engine wants from the loop below.
struct Ways {
    tick: fn(),
    ends_by_word: bool,
}

fn watch(
    s: &'static Session,
    game: Object<'_>,
    thread: &EngineThread<'_>,
    ways: &Ways,
) -> HostResult<(i32, String)> {
    let mut paused = false;
    let mut leaving: Option<Instant> = None;
    let limit = s.rules.mode(s.options.mode).map_or(0, |m| m.leave_ms);
    loop {
        let timeout = if s.rules.classic {
            5
        } else if let Some(since) = leaving {
            limit
                .saturating_sub(since.elapsed().as_millis() as u64)
                .max(1)
        } else {
            s.save_timeout()
        };
        let ended = thread.ended_within(timeout)?;
        (ways.tick)();
        if ended && (!ways.ends_by_word || lock(&s.farewell).is_some()) {
            break;
        }
        if ended {
            // Waiting for a thread that is over does not wait.
            blocking(s.parts.turns, || {
                std::thread::sleep(Duration::from_millis(5));
            });
        }
        if let Some(since) = leaving {
            if since.elapsed() > Duration::from_millis(limit) {
                give_up(s);
                return Ok((0, "the engine was still busy".into()));
            }
            continue;
        }
        let leave = s.leave.load(Acquire);
        let pause = s.pause.load(Acquire) && !leave;
        // Pausing waits until the map has loaded. Going on is always possible.
        if pause != paused && (!pause || s.loaded.load(Acquire)) {
            game.send(if pause { Verb::Pause } else { Verb::Resume });
            paused = pause;
        }
        if s.take_save_request() {
            game.send(Verb::SaveLayout);
        }
        if s.checkpoint.swap(false, AcqRel) {
            note!("a checkpoint is asked for");
            game.make_checkpoint(s.rules.title);
        }
        // After that word the engine hands nothing over any more. A map that is being saved has a time limit of its own.
        if leave && !s.is_saving() {
            note!("ending the match");
            game.send(Verb::Leave);
            leaving = Some(Instant::now());
        }
    }
    match lock(&s.farewell).take() {
        Some(farewell) => Ok(farewell),
        None if leaving.is_none() && s.frames.load(Relaxed) == 0 => Err(HostError(
            "the engine ended before its first picture".into(),
        )),
        None => Ok((0, String::new())),
    }
}

/// The engine may go on showing its results after it was told to leave. Its next picture is its last.
fn give_up(s: &'static Session) {
    note!("the engine did not end in time and is left behind");
    s.retire.store(true, Release);
    blocking(s.parts.turns, || {
        let end = Instant::now() + Duration::from_millis(800);
        while !s.retired.load(Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_and_names_of_matches() {
        let (seed, guid) = seed_and_guid(Some(0x1234));
        assert_eq!(seed, 0x1234);
        // windows::core::GUID::from_u128, as in memory.
        assert_eq!(
            guid_bytes(guid),
            [0, 0, 0, 0, 0, 0, 0x34, 0x12, 0x80, 0, 0, 0, 0, 0, 0, 1]
        );
        let ((a, x), (_, y)) = (seed_and_guid(None), seed_and_guid(None));
        assert!(a & 1 == 1 && a > 1 && x != y);
        assert_eq!((x >> 76 & 0xf, x >> 62 & 3), (4, 2));
    }
}
