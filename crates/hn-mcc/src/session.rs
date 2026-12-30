//! One match: what the engine's callbacks need to know, and what they report.
use crate::{
    EngineRules, Folders, NOT_STARTED, SaveResult, Table,
    engine::Object,
    options::{self, valid_creation},
    text::Text,
};
use hn_abi::{
    D3D11Backend, HostError, HostResult, ImageLoader, InputHost, TurnScheduler, Win32Host,
    services::{GraphicsObjects, MatchOptions, MatchState, PadState, blocking},
};
use std::{
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::*},
    },
    time::Instant,
};

/// The other parts of the app that a match needs.
#[derive(Clone, Copy)]
pub struct Parts {
    pub turns: &'static dyn TurnScheduler,
    pub images: &'static dyn ImageLoader,
    pub windows: &'static dyn Win32Host,
    pub graphics: &'static dyn D3D11Backend,
    pub input: &'static dyn InputHost,
    /// The converted engine has the change that lets more than [`EngineRules::campaign_group`] players into the
    /// campaign. Today's host patches the engine's code for that; a converted engine has to be built with it.
    pub large_groups: bool,
}

/// A lock that a panic elsewhere cannot spoil. Never held during a call into the game or a wait for the turn.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
pub(crate) struct Player {
    pub reads: AtomicU32,
    pub named: AtomicBool,
}

/// Addresses of what the engine keeps for as long as the program runs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fixed {
    pub events: u64,
    pub guid: u64,
    pub profiles: [u64; 4],
}

#[derive(Debug, Default)]
struct Save {
    /// Counts up; 0 is none.
    last: u32,
    waiting: Option<(u32, Instant)>,
    /// The engine has been asked for `waiting`.
    asked: bool,
    done: Option<(u32, SaveResult)>,
}

pub(crate) struct Session {
    pub parts: Parts,
    pub rules: &'static EngineRules,
    pub options: MatchOptions,
    pub table: Table,
    pub folders: Folders,
    pub graphics: GraphicsObjects,
    pub text: Mutex<Text>,
    pub fixed: OnceLock<Fixed>,
    pub players: [Player; 4],
    /// The engine's own number for what it is doing; 1 and 9 are play.
    pub stage: AtomicI32,
    pub frames: AtomicU64,
    pub loaded: AtomicBool,
    pub played: AtomicBool,
    progress: AtomicU32,
    /// Asked for by the app.
    pub control_event: Mutex<Option<(u64, hn_abi::GuestFn)>>,
    pub leave: AtomicBool,
    pub pause: AtomicBool,
    pub menu_pressed: AtomicBool,
    /// Asked for by a check.
    pub checkpoint: AtomicBool,
    /// The engine did not end in time: its next picture is its last.
    pub retire: AtomicBool,
    pub retired: AtomicBool,
    pub forge: AtomicBool,
    save: Mutex<Save>,
    /// What the engine said when it ended.
    pub farewell: Mutex<Option<(i32, String)>>,
    ended: Mutex<Option<(i32, String)>>,
    /// The newest one, until somebody takes it.
    pub saved_game: Mutex<Option<Vec<u8>>>,
    /// Entries of our tables that have no function of their own and were called.
    quiet: [AtomicBool; 512],
}

/// Every match since the program started. An engine thread that is slow to end still finds its own.
static SESSIONS: RwLock<Vec<&'static Session>> = RwLock::new(Vec::new());

pub(crate) fn session(number: u64) -> Option<&'static Session> {
    let all = SESSIONS.read().unwrap_or_else(PoisonError::into_inner);
    all.get(usize::try_from(number).ok()?).copied()
}

impl Session {
    pub fn new(
        parts: Parts,
        rules: &'static EngineRules,
        options: MatchOptions,
        table: Table,
        folders: Folders,
        graphics: GraphicsObjects,
        text: Text,
    ) -> Self {
        Self {
            parts,
            rules,
            options,
            table,
            folders,
            graphics,
            text: Mutex::new(text),
            fixed: OnceLock::new(),
            players: Default::default(),
            stage: AtomicI32::new(-1),
            frames: AtomicU64::new(0),
            loaded: AtomicBool::new(false),
            played: AtomicBool::new(false),
            progress: AtomicU32::new(0),
            control_event: Mutex::default(),
            leave: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            menu_pressed: AtomicBool::new(false),
            checkpoint: AtomicBool::new(false),
            retire: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            forge: AtomicBool::new(false),
            save: Mutex::default(),
            farewell: Mutex::default(),
            ended: Mutex::default(),
            saved_game: Mutex::default(),
            quiet: [const { AtomicBool::new(false) }; 512],
        }
    }

    /// Kept for as long as the program runs, like everything the engine may still look at. Gives its number too.
    pub fn keep(self) -> (u64, &'static Self) {
        let kept: &'static Self = Box::leak(Box::new(self));
        let mut all = SESSIONS.write().unwrap_or_else(PoisonError::into_inner);
        all.push(kept);
        (all.len() as u64 - 1, kept)
    }

    pub fn seats(&self) -> usize {
        self.options.players as usize
    }

    pub fn state(&self) -> MatchState {
        if let Some((reason, message)) = lock(&self.ended).clone() {
            MatchState::Ended { reason, message }
        } else if self.played.load(Acquire) {
            MatchState::Playing
        } else {
            MatchState::Loading(f32::from_bits(self.progress.load(Relaxed)))
        }
    }

    pub fn end(&self, reason: i32, message: String) {
        lock(&self.ended).get_or_insert((reason, message));
    }

    pub fn has_ended(&self) -> bool {
        lock(&self.ended).is_some()
    }

    // --- Called by the engine ---

    /// SetEvent has a native, turn-independent entry. The lock keeps its
    /// handle alive, and the caller supplies only private register storage.
    pub fn signal_control(&self) {
        let guard = lock(&self.control_event);
        if let Some((handle, set)) = *guard {
            let mut ctx = hn_abi::GuestCtx {
                rcx: handle,
                ..Default::default()
            };
            // SAFETY: our SetEvent reads only rcx, never publishes ctx and
            // synchronizes directly on the Windows handle table.
            unsafe { set(&mut ctx) };
        }
    }

    pub fn change(&self, next: i32) {
        if let Some(loads) = loads(next) {
            hn_abi::loading::set(loads);
        }
        match next {
            1 | 9 => {
                self.loaded.store(true, Release);
                self.played.store(true, Release);
                if self.pause.load(Acquire) {
                    self.signal_control();
                }
            }
            0 | 5 | 10 | 13 => self.loaded.store(false, Release),
            _ => {}
        }
        if self.stage.swap(next, AcqRel) != next {
            note!("stage {next} at picture {}", self.frames.load(Relaxed));
        }
    }

    /// A saved game at a checkpoint. Only the campaign can go on from one, and less than a page is none.
    pub fn keep_saved_game(&self, game: &[u8]) {
        let kept = self.options.mode == 1 && game.len() >= 4096;
        note!(
            "a saved game of {} bytes, {}",
            game.len(),
            if kept { "kept" } else { "not kept" }
        );
        if kept {
            *lock(&self.saved_game) = Some(game.to_vec());
        }
    }

    pub fn load_progress(&self, step: i32, fraction: f32) {
        let fraction = if fraction.is_finite() { fraction } else { 0.0 }.clamp(0.0, 1.0);
        let before = f32::from_bits(self.progress.swap(fraction.to_bits(), Relaxed));
        if (before * 10.0) as i32 != (fraction * 10.0) as i32 {
            note!("loading, step {step}, {fraction:.1}");
        }
    }

    /// The newest state of a controller. Let go of while the menu is open and once the match is ending.
    pub fn pad(&self, player: usize) -> PadState {
        if self.players[player].reads.fetch_add(1, Relaxed) == 0 {
            note!("player {} is read", player + 1);
        }
        if self.pause.load(Acquire) || self.leave.load(Acquire) {
            return PadState::default();
        }
        self.parts.input.pad(player).unwrap_or_default()
    }

    pub fn quiet_entry(&self, entry: usize) {
        if !self.quiet[entry].swap(true, Relaxed) {
            let (table, slot) = (entry / 256, entry % 256);
            let table = ["IGameEngineHost", "events"][table];
            note!("{table} entry {slot} was called and answers 0, as in today's app");
        }
    }

    // --- Forge ---

    /// Asks for the layout; `None` if this is not Forge, or one is being saved already.
    pub fn request_save(&self) -> Option<u32> {
        let mut save = lock(&self.save);
        if !self.forge.load(Acquire) || save.waiting.is_some() || self.has_ended() {
            return None;
        }
        save.last += 1;
        save.waiting = Some((save.last, Instant::now()));
        save.asked = false;
        Some(save.last)
    }

    /// A map was asked for, and has neither come nor taken too long.
    pub fn is_saving(&self) -> bool {
        lock(&self.save).waiting.is_some()
    }

    /// The only timer needed in normal play is an outstanding save.
    pub fn save_timeout(&self) -> u64 {
        let save = lock(&self.save);
        match save.waiting {
            Some((_, since)) if save.asked => {
                7501u64.saturating_sub(since.elapsed().as_millis() as u64)
            }
            _ => u64::from(u32::MAX),
        }
    }

    /// Should the engine be asked for its layout now?
    pub fn take_save_request(&self) -> bool {
        let mut save = lock(&self.save);
        let Some((number, since)) = save.waiting else {
            return false;
        };
        if save.asked {
            if since.elapsed().as_millis() > 7500 {
                save.waiting = None;
                save.done = Some((number, SaveResult::TooSlow));
            }
            return false;
        }
        if !self.loaded.load(Acquire) {
            save.waiting = None;
            save.done = Some((number, SaveResult::NotPlaying));
            return false;
        }
        save.asked = true;
        true
    }

    /// The engine hands over its layout. One that no save is waiting for is dropped.
    pub fn layout(&self, layout: Object<'_>) {
        let Some((number, _)) = lock(&self.save).waiting.take() else {
            return;
        };
        let done = match self.keep_layout(layout, number) {
            Ok(name) => SaveResult::Saved(name),
            Err(e) => SaveResult::Failed(e.0),
        };
        note!("Forge save {number}: {done:?}");
        lock(&self.save).done = Some((number, done));
        // Leaving waits for this.
        if self.leave.load(Acquire) {
            self.signal_control();
        }
    }

    fn keep_layout(&self, layout: Object<'_>, number: u32) -> HostResult<String> {
        let map = self.options.map;
        if !layout.exists() || layout.map() != Some(map) {
            return Err(HostError("the engine gave no layout of this map".into()));
        }
        let bytes = layout.serialized();
        let bytes = bytes.ok_or_else(|| HostError("the engine's layout has no data".into()))?;
        // Seconds since 1970 fit until 2106, and keep saves of different matches apart.
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed();
        let now = now.map_or(0, |d| d.as_secs() as u32);
        let start = options::creation_prefix(self.rules, map);
        let name = format!("{start}{now}-{number}.mvar");
        debug_assert!(valid_creation(self.rules, map, &name));
        blocking(self.parts.turns, || {
            self.folders.save_creation(&name, &bytes)
        })?;
        Ok(name)
    }

    pub fn take_save_result(&self) -> Option<(u32, SaveResult)> {
        lock(&self.save).done.take()
    }

    pub fn fail(&self, error: HostError) {
        note!("stopped: {error}");
        self.end(NOT_STARTED, error.0);
    }
}

/// Does the engine load from this stage on, or play? The others change nothing.
fn loads(stage: i32) -> Option<bool> {
    match stage {
        0 => Some(true),
        1 | 5 | 9 | 10 | 13 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_hurry_ends_before_the_first_step_of_play() {
        let mut loads = false;
        // Loading, all loaded, play, the end; then the next map of a mission.
        let told = [0, 7, 1, 10, 5, 0, 1].map(|stage| {
            loads = super::loads(stage).unwrap_or(loads);
            loads
        });
        assert_eq!(told, [true, true, false, false, false, true, false]);
    }
}
