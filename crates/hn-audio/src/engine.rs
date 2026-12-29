//! One XAudio2 engine: its voices, how they are joined, and the pass that mixes them.
//!
//! Who holds the turn may change the state, and the mixer holds it during a pass. The lock is there because game code that
//! the mixer calls may give the turn up in the middle of a pass. So it is never held while game code runs, and after every
//! such call the mixer looks its voice up again.
use crate::{
    AudioServices, clock,
    com::hresult,
    dsp::{Filter, FilterDesc, RateChange, default_levels, mix},
    effects::{Effect, EffectDesc, GameEffect, Kind, MOST_CHANNELS, SOUND_BYTES},
    guest::{method, read, write},
    output::Output,
    pacer::{PASS, Pacer},
    report::{PASSES_A_SECOND, Stats, lock},
    reverb::Settings,
    source::{Event, Fetch, Source, step},
};
use hn_abi::{
    GuestCtx, HostResult, host_fn, loud_stop,
    memory::Protection,
    services::{AudioOutput, ThreadId, ThreadStart, blocking},
};
use std::io::Write as _;
use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU32, Ordering::*},
    },
    time::Duration,
};

pub const NO_PITCH: u32 = 0x2;
pub const NO_RATE_CHANGE: u32 = 0x4;
pub const USE_FILTER: u32 = 0x8;
const SEND_USES_FILTER: u32 = 0x80;
/// Passes of silence after which a stopped voice's echoes are over: half a second.
const TAIL_OVER: u32 = PASSES_A_SECOND / 2;
/// `THREAD_PRIORITY_TIME_CRITICAL`, which XAudio2 gives its own thread. Only orders the queue for the turn.
const PRIORITY: i32 = 15;

const OBJECT_MAGIC: u64 = u64::from_le_bytes(*b"hn sound");
const OBJECT_BYTES: u64 = 32;
const OBJECTS_A_BLOCK: u64 = 512;
/// Room for a method table.
pub const TABLE_BYTES: u64 = 32 * 8;

/// What the game's pointer to an engine or a voice leads to.
#[repr(C)]
#[derive(Clone, Copy)]
struct Object {
    table: u64,
    magic: u64,
    engine: *const Engine,
    id: VoiceId,
}
const _: () = assert!(size_of::<Object>() as u64 == OBJECT_BYTES);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceId {
    index: u32,
    generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceKind {
    Master,
    Submix,
    Source,
}

struct Send {
    to: VoiceId,
    filter: Option<Filter>,
    levels: Vec<f32>,
    /// The levels at the end of the last pass, volume included. `None` starts at the new ones.
    before: Option<[f32; MOST_CHANNELS * MOST_CHANNELS]>,
}

pub struct Voice {
    pub object: u64,
    pub kind: VoiceKind,
    pub flags: u32,
    /// What comes in.
    pub channels: usize,
    pub rate: u32,
    stage: u32,
    sends: Vec<Send>,
    effects: Vec<Effect>,
    pub volume: f32,
    pub channel_volumes: Vec<f32>,
    filter: Filter,
    callback: u64,
    pub running: bool,
    /// Passes of silence so far, of a stopped voice whose effects may still sound.
    tail: Option<u32>,
    pub ratio: f32,
    most_ratio: f32,
    pub source: Option<Source>,
    /// What others have sent in this pass. Empty if nobody has.
    bus: Vec<f32>,
    change: RateChange,
    /// Of the last voice: its levels at the end of the last pass, as in [`Send`].
    before: Option<[f32; MOST_CHANNELS * MOST_CHANNELS]>,
}

impl Voice {
    pub fn out_channels(&self) -> usize {
        self.effects.last().map_or(self.channels, |e| e.to)
    }
    pub fn filter(&self) -> Option<FilterDesc> {
        (self.flags & USE_FILTER != 0).then_some(self.filter.desc)
    }
    pub fn effect(&self, n: u32) -> Option<&Effect> {
        self.effects.get(n as usize)
    }
}

/// A change to a voice that the game may put off until `CommitChanges`. Already checked.
pub enum Change {
    Volume(f32),
    ChannelVolumes(Vec<f32>),
    Levels(VoiceId, Vec<f32>),
    Filter(FilterDesc),
    SendFilter(VoiceId, FilterDesc),
    Ratio(f32),
    Effect(u32, bool),
    EffectSettings(u32, Vec<u8>),
    Start,
    Stop { tails: bool },
    ExitLoop,
}

#[derive(Default)]
struct Slot {
    generation: u32,
    voice: Option<Box<Voice>>,
}

#[derive(Default)]
pub struct State {
    slots: Vec<Slot>,
    pub master: Option<VoiceId>,
    pub output: Option<Output>,
    /// Counts starts and outputs, so that the mixer begins a new grid for each.
    epoch: u64,
    pub running: bool,
    pub engine_callbacks: Vec<u64>,
    later: Vec<(u32, VoiceId, Change)>,
    /// The voice whose game code the mixer is in right now.
    busy: Option<VoiceId>,
    quit: bool,
    /// Game memory of this engine, and unused places for objects in it.
    blocks: Vec<u64>,
    free_objects: Vec<u64>,
}

impl State {
    pub fn voice(&mut self, id: VoiceId) -> Option<&mut Voice> {
        let slot = self.slots.get_mut(id.index as usize)?;
        slot.voice
            .as_deref_mut()
            .filter(|_| slot.generation == id.generation)
    }
    pub fn voices(&self) -> impl Iterator<Item = &Voice> {
        self.slots.iter().filter_map(|s| s.voice.as_deref())
    }
    fn ids(&self) -> impl Iterator<Item = (VoiceId, &Voice)> {
        self.slots.iter().zip(0..).filter_map(|(slot, index)| {
            let id = VoiceId {
                index,
                generation: slot.generation,
            };
            slot.voice.as_deref().map(|voice| (id, voice))
        })
    }

    /// The send of `from` that `to` names; 0 is the only one there is.
    fn send_place(&mut self, from: VoiceId, to: Option<VoiceId>) -> Option<usize> {
        let sends = &self.voice(from)?.sends;
        match to {
            None => (sends.len() == 1).then_some(0),
            Some(to) => sends.iter().position(|s| s.to == to),
        }
    }

    pub fn levels(&mut self, from: VoiceId, to: Option<VoiceId>) -> Option<&[f32]> {
        let place = self.send_place(from, to)?;
        self.voice(from).map(|v| &v.sends[place].levels[..])
    }
    pub fn send_filter(&mut self, from: VoiceId, to: Option<VoiceId>) -> Option<FilterDesc> {
        let place = self.send_place(from, to)?;
        self.voice(from)?.sends[place]
            .filter
            .as_ref()
            .map(|f| f.desc)
    }
    /// The voice that `to` stands for when `from` sends to it.
    pub fn send_target(&mut self, from: VoiceId, to: Option<VoiceId>) -> Option<VoiceId> {
        let place = self.send_place(from, to)?;
        self.voice(from).map(|v| v.sends[place].to)
    }

    fn apply(&mut self, id: VoiceId, change: Change) {
        let place = match &change {
            Change::Levels(to, _) | Change::SendFilter(to, _) => self.send_place(id, Some(*to)),
            _ => None,
        };
        let Some(voice) = self.voice(id) else { return };
        match change {
            Change::Volume(volume) => voice.volume = volume,
            Change::ChannelVolumes(volumes) if volumes.len() == voice.out_channels() => {
                voice.channel_volumes = volumes;
            }
            Change::Levels(_, levels) => {
                if let Some(send) = place.map(|n| &mut voice.sends[n])
                    && send.levels.len() == levels.len()
                {
                    send.levels = levels;
                }
            }
            Change::Filter(desc) => voice.filter.desc = desc,
            Change::SendFilter(_, desc) => {
                if let Some(filter) = place.and_then(|n| voice.sends[n].filter.as_mut()) {
                    filter.desc = desc;
                }
            }
            Change::Ratio(ratio) => voice.ratio = ratio.clamp(1.0 / 1024.0, voice.most_ratio),
            Change::Effect(n, enabled) => {
                if let Some(effect) = voice.effects.get_mut(n as usize) {
                    effect.enabled = enabled;
                }
            }
            Change::EffectSettings(n, bytes) => {
                if let Some(effect) = voice.effects.get_mut(n as usize) {
                    effect.waiting.push(bytes);
                }
            }
            Change::Start => {
                if !voice.running && voice.tail.is_none() {
                    voice.sends.iter_mut().for_each(|s| s.before = None);
                }
                (voice.running, voice.tail) = (true, None);
            }
            Change::Stop { tails } => {
                if voice.running && tails && !voice.effects.is_empty() {
                    voice.tail = Some(0);
                } else if !tails {
                    voice.tail = None;
                }
                voice.running = false;
            }
            Change::ExitLoop => {
                if let Some(source) = &mut voice.source {
                    source.exit_loop();
                }
            }
            Change::ChannelVolumes(_) => {}
        }
    }

    /// Now if `later` is 0 (`XAUDIO2_COMMIT_NOW`), otherwise with [`commit`](Self::commit).
    pub fn change(&mut self, id: VoiceId, change: Change, later: u32) {
        if later == 0 {
            self.apply(id, change);
        } else {
            self.later.push((later, id, change));
        }
    }

    /// Makes the changes of one set, or of all sets for 0, in the order the game asked for them.
    pub fn commit(&mut self, set: u32) {
        let mut waiting = std::mem::take(&mut self.later);
        for (_, id, change) in waiting.extract_if(.., |w| set == 0 || w.0 == set) {
            self.apply(id, change);
        }
        self.later = waiting;
    }

    fn default_sends(&mut self) -> Option<Vec<(VoiceId, bool)>> {
        self.master.map(|master| vec![(master, false)])
    }
}

/// `XAUDIO2_SEND_DESCRIPTOR`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct SendDesc {
    flags: u32,
    voice: u64,
}

/// A count and the address of that many `T`: `XAUDIO2_VOICE_SENDS` and `XAUDIO2_EFFECT_CHAIN`, 12 bytes.
///
/// # Safety
/// `at` is such a structure of the game.
unsafe fn read_list<T: Copy>(at: u64, most: u32) -> Option<Vec<T>> {
    // SAFETY: the caller's promise.
    unsafe {
        let (count, items) = (read::<u32>(at), read::<u64>(at + 4));
        if count > most || (count > 0 && items == 0) {
            return None;
        }
        Some(
            (0..u64::from(count))
                .map(|n| read(items + n * size_of::<T>() as u64))
                .collect(),
        )
    }
}

/// What the game asks for when it makes a voice.
pub struct NewVoice {
    pub kind: VoiceKind,
    pub flags: u32,
    pub channels: usize,
    pub rate: u32,
    pub stage: u32,
    pub most_ratio: f32,
    pub callback: u64,
    pub source: Option<Source>,
    /// Addresses of the lists, or 0.
    pub sends: u64,
    pub effects: u64,
}

pub struct Engine {
    pub services: AudioServices,
    pub stats: Arc<Stats>,
    state: Mutex<State>,
    /// Start, stop, quit; and the mixer is out of game code.
    changed: Condvar,
    refs: AtomicU32,
    mixer: OnceLock<ThreadId>,
    output: Option<AudioOutput>,
    /// The first block of game memory: tables, two buffers for effects, objects.
    memory: u64,
}

/// What the mixer keeps from pass to pass. Its buffers grow to their size in the first passes.
#[derive(Default)]
pub struct Mixer {
    /// The sound of the voice at hand.
    sound: Vec<f32>,
    input: Vec<f32>,
    spare: Vec<f32>,
    filtered: Vec<f32>,
    ids: Vec<(u32, VoiceId)>,
    callbacks: Vec<u64>,
    effects_ns: u64,
    /// The finished pass.
    pub out: Vec<f32>,
}

/// While it lives the mixer is in game code for one voice.
struct Busy<'a>(&'a Engine);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.state().busy = None;
        self.0.changed.notify_all();
    }
}

const TABLES: usize = 4;
const BUFFERS: u64 = TABLES as u64 * TABLE_BYTES;
const FIRST_OBJECT: u64 = BUFFERS + 2 * SOUND_BYTES;
/// Methods of `IXAudio2VoiceCallback`.
const PASS_START: (u64, &str) = (0, "IXAudio2VoiceCallback::OnVoiceProcessingPassStart");
const PASS_END: (u64, &str) = (1, "IXAudio2VoiceCallback::OnVoiceProcessingPassEnd");

impl Engine {
    /// An engine without a mixer. `output` is `None` for one whose passes somebody takes by hand.
    pub fn create(
        services: AudioServices,
        stats: Arc<Stats>,
        output: Option<AudioOutput>,
    ) -> HostResult<Arc<Self>> {
        let size = (FIRST_OBJECT + OBJECTS_A_BLOCK * OBJECT_BYTES).next_multiple_of(1 << 14);
        let memory = services
            .windows
            .allocate(None, size, Protection::ReadWrite)?
            .address;
        for (n, table) in crate::com::TABLES.iter().enumerate() {
            for (slot, function) in table.iter().enumerate() {
                let at = memory + n as u64 * TABLE_BYTES + 8 * slot as u64;
                // SAFETY: inside the new memory; no table is longer than 32.
                unsafe { write(at, services.images.address_of(function)) };
            }
        }
        let engine = Arc::new(Self {
            services,
            stats,
            state: Mutex::new(State {
                running: true,
                blocks: vec![memory],
                free_objects: objects(memory + FIRST_OBJECT),
                ..State::default()
            }),
            changed: Condvar::new(),
            refs: AtomicU32::new(1),
            mixer: OnceLock::new(),
            output,
            memory,
        });
        // The game's pointer has a share of its own, which `release` takes back.
        let object = engine.new_object(
            Arc::into_raw(engine.clone()),
            0,
            VoiceId {
                index: u32::MAX,
                generation: 0,
            },
        );
        debug_assert_eq!(object, engine.address());
        Ok(engine)
    }

    pub fn address(&self) -> u64 {
        self.memory + FIRST_OBJECT
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn new_object(&self, engine: *const Self, table: u64, id: VoiceId) -> u64 {
        let free = self.state().free_objects.pop();
        let at = free.unwrap_or_else(|| {
            let size = OBJECTS_A_BLOCK * OBJECT_BYTES;
            match self
                .services
                .windows
                .allocate(None, size, Protection::ReadWrite)
            {
                Ok(block) => {
                    let mut state = self.state();
                    state.blocks.push(block.address);
                    state.free_objects = objects(block.address);
                    state.free_objects.pop().unwrap_or(block.address)
                }
                Err(e) => loud_stop(&format!("XAudio2: no memory for a voice: {e}")),
            }
        });
        let table = self.memory + table * TABLE_BYTES;
        // SAFETY: a free place in our game memory.
        unsafe {
            write(
                at,
                Object {
                    table,
                    magic: OBJECT_MAGIC,
                    engine,
                    id,
                },
            )
        };
        at
    }

    /// The engine and voice behind a pointer from the game. Stops by name if it is not one.
    ///
    /// # Safety
    /// `object` can be read, and the engine is not used after its last `Release`.
    pub unsafe fn find<'a>(object: u64, method: &str) -> (&'a Self, VoiceId) {
        // SAFETY: the caller's promise.
        let o = unsafe { Self::lookup(object, method) };
        (unsafe { &*o.engine }, o.id)
    }

    unsafe fn lookup(object: u64, method: &str) -> Object {
        let known = (object != 0).then(|| unsafe { read::<Object>(object) });
        match known.filter(|o| o.magic == OBJECT_MAGIC) {
            Some(o) => o,
            None => loud_stop(&format!(
                "XAudio2: {method} on {object:#x}, which is no voice or engine (any more)"
            )),
        }
    }

    /// The voice behind a pointer from the game in a list or argument. `None` for a null pointer.
    ///
    /// # Safety
    /// As for [`find`](Self::find).
    pub unsafe fn voice_at(object: u64, method: &str) -> Option<VoiceId> {
        // SAFETY: the caller's promise.
        (object != 0).then(|| unsafe { Self::find(object, method) }.1)
    }

    pub fn start_mixer(self: &Arc<Self>) -> HostResult<()> {
        let argument = Arc::into_raw(self.clone()) as u64;
        let start = ThreadStart {
            entry: mixer_main,
            argument,
            stack_size: 1 << 20,
            priority: PRIORITY,
            suspended: false,
        };
        let thread = self.services.turns.spawn(start).inspect_err(|_| {
            // SAFETY: the share made above, which no thread has taken.
            drop(unsafe { Arc::from_raw(argument as *const Self) });
        })?;
        let _ = self.mixer.set(thread);
        Ok(())
    }

    fn on_mixer(&self) -> bool {
        self.mixer
            .get()
            .is_some_and(|&mixer| self.services.turns.current_thread() == mixer)
    }

    // --- making and ending voices, on game threads ---

    /// Reads a list of sends and checks it for a voice at `stage` whose sound leaves at `rate` (`None`: any).
    ///
    /// # Safety
    /// `at` is 0 or a list from the game.
    unsafe fn read_sends(
        &self,
        at: u64,
        stage: u32,
        rate: Option<u32>,
    ) -> Option<(Vec<(VoiceId, bool)>, u32)> {
        let mut state = self.state();
        let master = state.master?;
        let master_rate = state.voice(master)?.rate;
        let sends = if at == 0 {
            state.default_sends()?
        } else {
            // SAFETY: the caller's promise.
            let list = unsafe { read_list::<SendDesc>(at, 64) }?;
            let mut sends = Vec::with_capacity(list.len());
            for send in list {
                // SAFETY: a voice or null.
                let to = unsafe { Self::voice_at(send.voice, "a send") }.unwrap_or(master);
                if sends.iter().any(|&(other, _)| other == to) {
                    return None;
                }
                sends.push((to, send.flags & SEND_USES_FILTER != 0));
            }
            sends
        };
        // A submix's own rate may differ from that of its targets, but all targets have one rate.
        let mut common = None;
        for &(to, _) in &sends {
            let target = state.voice(to)?;
            let later = match target.kind {
                VoiceKind::Source => false,
                VoiceKind::Submix => target.stage > stage,
                VoiceKind::Master => true,
            };
            if !later || *common.get_or_insert(target.rate) != target.rate {
                return None;
            }
        }
        let common = common.unwrap_or(master_rate);
        rate.is_none_or(|r| r == common).then_some((sends, common))
    }

    fn make_sends(state: &mut State, channels: usize, sends: Vec<(VoiceId, bool)>) -> Vec<Send> {
        let make = |(to, filter): (VoiceId, bool)| {
            let into = state.voice(to)?.channels;
            Some(Send {
                to,
                filter: filter.then(Filter::default),
                levels: default_levels(channels, into),
                before: None,
            })
        };
        sends.into_iter().filter_map(make).collect()
    }

    /// Takes the effects of a list into a voice with this input. Those already taken are let go if one fails.
    ///
    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and `at` is 0 or a list from the game.
    unsafe fn read_effects(
        &self,
        ctx: *mut GuestCtx,
        at: u64,
        channels: usize,
        rate: u32,
    ) -> Result<Vec<Effect>, u32> {
        if at == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: the caller's promise, here and below.
        let list = unsafe { read_list::<EffectDesc>(at, 64) }.ok_or(hresult::INVALID_CALL)?;
        let (mut effects, mut channels) = (Vec::with_capacity(list.len()), channels);
        for desc in list {
            match unsafe { Effect::new(&self.services, ctx, desc, channels, rate) } {
                Ok(effect) => {
                    channels = effect.to;
                    effects.push(effect);
                }
                Err(hr) => {
                    unsafe { self.release_effects(ctx, effects) };
                    return Err(hr);
                }
            }
        }
        Ok(effects)
    }

    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and no voice has these effects any more.
    unsafe fn release_effects(&self, ctx: *mut GuestCtx, effects: Vec<Effect>) {
        for effect in effects {
            // SAFETY: the caller's promise.
            unsafe { effect.release(&self.services, ctx) };
        }
    }

    /// The game address of a new voice, or an error code.
    ///
    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and the addresses in `new` are what they should be.
    pub unsafe fn new_voice(&self, ctx: *mut GuestCtx, new: NewVoice) -> Result<u64, u32> {
        if !(1..=MOST_CHANNELS).contains(&new.channels) || !(1000..=200_000).contains(&new.rate) {
            return Err(hresult::INVALID_CALL);
        }
        let whole_passes = new.rate.is_multiple_of(PASSES_A_SECOND);
        // SAFETY: the caller's promise, here and below.
        let (sends, out_rate) = match new.kind {
            VoiceKind::Master => {
                if self.state().master.is_some() || !whole_passes {
                    return Err(hresult::INVALID_CALL);
                }
                (Vec::new(), new.rate)
            }
            VoiceKind::Submix if !whole_passes => return Err(hresult::INVALID_CALL),
            _ => unsafe { self.read_sends(new.sends, new.stage, None) }
                .ok_or(hresult::INVALID_CALL)?,
        };
        if new.kind == VoiceKind::Source && new.flags & NO_RATE_CHANGE != 0 && new.rate != out_rate
        {
            return Err(hresult::INVALID_CALL);
        }
        // A source's sound is brought to the rate of its targets first; a submix works at its own.
        let effect_rate = if new.kind == VoiceKind::Source {
            out_rate
        } else {
            new.rate
        };
        let effects = unsafe { self.read_effects(ctx, new.effects, new.channels, effect_rate) }?;
        let output = if new.kind == VoiceKind::Master {
            let open = || Output::open(self.output, new.channels, new.rate, self.stats.clone(), 0);
            // Making the thread or opening the device takes a while.
            match blocking(self.services.turns, open) {
                Ok(output) => Some(output),
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "sound: {e}");
                    unsafe { self.release_effects(ctx, effects) };
                    return Err(hresult::NO_DEVICE);
                }
            }
        } else {
            None
        };
        let table = match new.kind {
            VoiceKind::Master => 1,
            VoiceKind::Submix => 2,
            VoiceKind::Source => 3,
        };
        let id = {
            let mut state = self.state();
            if output.is_some() && state.master.is_some() {
                drop(state);
                blocking(self.services.turns, || drop(output));
                unsafe { self.release_effects(ctx, effects) };
                return Err(hresult::INVALID_CALL);
            }
            let index = state
                .slots
                .iter()
                .position(|s| s.voice.is_none())
                .unwrap_or_else(|| {
                    state.slots.push(Slot::default());
                    state.slots.len() - 1
                });
            VoiceId {
                index: index as u32,
                generation: state.slots[index].generation,
            }
        };
        let object = self.new_object(self, table, id);
        let mut state = self.state();
        let out_channels = effects.last().map_or(new.channels, |e| e.to);
        let sends = Self::make_sends(&mut state, out_channels, sends);
        state.slots[id.index as usize].voice = Some(Box::new(Voice {
            object,
            kind: new.kind,
            flags: new.flags,
            channels: new.channels,
            rate: new.rate,
            stage: new.stage,
            sends,
            effects,
            volume: 1.0,
            channel_volumes: vec![1.0; out_channels],
            filter: Filter::default(),
            callback: new.callback,
            running: false,
            tail: None,
            ratio: 1.0,
            most_ratio: new.most_ratio,
            source: new.source,
            bus: Vec::new(),
            change: RateChange::default(),
            before: None,
        }));
        if let Some(output) = output {
            output.ring.set_fed(state.running);
            state.master = Some(id);
            state.output = Some(output);
            state.epoch += 1;
            self.changed.notify_all();
        }
        Ok(object)
    }

    /// Waits until the mixer is not in game code for this voice. It can only be there while we have the turn if that code
    /// gave the turn up.
    fn wait_until_idle(&self, id: VoiceId) {
        if self.on_mixer() {
            return;
        }
        while self.state().busy == Some(id) {
            blocking(self.services.turns, || {
                let wait = Duration::from_millis(10);
                let _unused = self
                    .changed
                    .wait_timeout_while(self.state(), wait, |s| s.busy == Some(id))
                    .unwrap_or_else(PoisonError::into_inner);
            });
        }
    }

    /// `DestroyVoice`. Does nothing, as XAudio2, while another voice sends to this one.
    ///
    /// # Safety
    /// `ctx` is this thread's and the thread holds the turn.
    pub unsafe fn destroy(&self, ctx: *mut GuestCtx, id: VoiceId) {
        self.wait_until_idle(id);
        let (voice, output) = {
            let mut state = self.state();
            // Waiting for a callback can give another thread time to reuse this slot.
            if state.voice(id).is_none() {
                return;
            }
            if state.voices().any(|v| v.sends.iter().any(|s| s.to == id)) {
                drop(state);
                let _ = writeln!(
                    std::io::stderr(),
                    "sound: the game ends a voice that others still send to; XAudio2 keeps it, and so do we"
                );
                return;
            }
            let slot = &mut state.slots[id.index as usize];
            let Some(voice) = slot.voice.take() else {
                return;
            };
            slot.generation = slot.generation.wrapping_add(1);
            state.later.retain(|w| w.1 != id);
            let is_master = state.master == Some(id);
            let output = if is_master { state.output.take() } else { None };
            if is_master {
                state.master = None;
                state.epoch += 1;
            }
            // SAFETY: our object; from now on the game's pointer is refused.
            unsafe { write(voice.object, [0u64; 4]) };
            state.free_objects.push(voice.object);
            (voice, output)
        };
        if output.is_some() {
            blocking(self.services.turns, || drop(output));
        }
        // SAFETY: the caller's promise; the voice is gone.
        unsafe { self.release_effects(ctx, voice.effects) };
    }

    /// `SetOutputVoices`.
    ///
    /// # Safety
    /// `at` is 0 or a list from the game.
    pub unsafe fn set_sends(&self, id: VoiceId, at: u64) -> Result<(), u32> {
        let (stage, kind, now) = {
            let mut state = self.state();
            let voice = state.voice(id).ok_or(hresult::INVALID_CALL)?;
            let (stage, kind) = (voice.stage, voice.kind);
            let first = voice.sends.first().map(|s| s.to);
            let target = first.or(state.master).ok_or(hresult::INVALID_CALL)?;
            (stage, kind, state.voice(target).map(|v| v.rate))
        };
        if kind == VoiceKind::Master {
            return Err(hresult::INVALID_CALL);
        }
        // SAFETY: the caller's promise.
        let (sends, _) = unsafe { self.read_sends(at, stage, now) }.ok_or(hresult::INVALID_CALL)?;
        let mut state = self.state();
        let channels = state.voice(id).map_or(0, |v| v.out_channels());
        let sends = Self::make_sends(&mut state, channels, sends);
        if let Some(voice) = state.voice(id) {
            voice.sends = sends;
        }
        Ok(())
    }

    /// `SetEffectChain`.
    ///
    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and `at` is 0 or a list from the game.
    pub unsafe fn set_effects(&self, ctx: *mut GuestCtx, id: VoiceId, at: u64) -> Result<(), u32> {
        let (channels, rate) = {
            let mut state = self.state();
            let voice = state.voice(id).ok_or(hresult::INVALID_CALL)?;
            let (channels, rate, kind) = (voice.channels, voice.rate, voice.kind);
            let first = voice.sends.first().map(|s| s.to);
            let target = first
                .or(state.master)
                .and_then(|to| state.voice(to))
                .map(|v| v.rate);
            (
                channels,
                if kind == VoiceKind::Source {
                    target.unwrap_or(rate)
                } else {
                    rate
                },
            )
        };
        // SAFETY: the caller's promise.
        let effects = unsafe { self.read_effects(ctx, at, channels, rate) }?;
        self.wait_until_idle(id);
        let old = {
            let mut state = self.state();
            let Some(voice) = state.voice(id) else {
                drop(state);
                // SAFETY: the caller's promise.
                unsafe { self.release_effects(ctx, effects) };
                return Err(hresult::INVALID_CALL);
            };
            let before = voice.out_channels();
            let old = std::mem::replace(&mut voice.effects, effects);
            let after = voice.out_channels();
            if after != before {
                voice.channel_volumes = vec![1.0; after];
                let sends = voice
                    .sends
                    .iter()
                    .map(|s| (s.to, s.filter.is_some()))
                    .collect();
                let sends = Self::make_sends(&mut state, after, sends);
                if let Some(voice) = state.voice(id) {
                    voice.sends = sends;
                }
            }
            old
        };
        // SAFETY: the caller's promise; the voice does not have them any more.
        unsafe { self.release_effects(ctx, old) };
        Ok(())
    }

    pub fn set_running(&self, running: bool) {
        let mut state = self.state();
        if state.running != running {
            state.running = running;
            state.epoch += 1;
            if let Some(output) = &state.output {
                output.ring.set_fed(running);
            }
        }
        drop(state);
        self.changed.notify_all();
    }

    pub fn add_ref(&self) -> u32 {
        self.refs.fetch_add(1, Relaxed) + 1
    }

    /// `Release`. The last one ends the mixer and everything that is left.
    ///
    /// # Safety
    /// `ctx` is this thread's, the thread holds the turn, and the game has a reference.
    pub unsafe fn release(object: u64, ctx: *mut GuestCtx) -> u32 {
        // Read the original raw Arc pointer, without deriving it from a shared borrow.
        let this = unsafe { Self::lookup(object, "IXAudio2::Release") }.engine;
        let left = unsafe { (&*this).release_ref(ctx) };
        if left == 0 {
            // The borrow in release_ref has ended. Return the share created for the game.
            unsafe { drop(Arc::from_raw(this)) };
        }
        left
    }

    unsafe fn release_ref(&self, ctx: *mut GuestCtx) -> u32 {
        let left = self.refs.fetch_sub(1, AcqRel) - 1;
        if left > 0 {
            return left;
        }
        if self.on_mixer() {
            loud_stop("XAudio2: IXAudio2::Release for the last time inside a sound callback");
        }
        {
            let mut state = self.state();
            state.quit = true;
            if let Some(output) = &state.output {
                output.ring.set_fed(false);
            }
        }
        self.changed.notify_all();
        if let Some(&mixer) = self.mixer.get() {
            self.services.turns.join(mixer, None);
        }
        let (voices, output, blocks) = {
            let mut state = self.state();
            let voices: Vec<_> = state
                .slots
                .iter_mut()
                .filter_map(|s| s.voice.take())
                .collect();
            (
                voices,
                state.output.take(),
                std::mem::take(&mut state.blocks),
            )
        };
        blocking(self.services.turns, || drop(output));
        for voice in voices {
            // SAFETY: the caller's promise; the mixer has ended.
            unsafe { self.release_effects(ctx, voice.effects) };
        }
        for block in blocks {
            if let Err(e) = self.services.windows.free(block) {
                loud_stop(&format!(
                    "XAudio2: game memory could not be given back: {e}"
                ));
            }
        }
        0
    }

    // --- the mixer ---

    /// Waits, without the turn, until a pass is due. False: the engine is ending.
    fn wait_for_pass(&self, pacer: &mut Pacer, epoch: &mut u64) -> bool {
        let mut state = self.state();
        loop {
            if state.quit {
                return false;
            }
            let ready = state.running && state.output.is_some();
            if ready && let Some(probe) = state.output.as_ref().and_then(Output::probe) {
                state = self.open_again(state, |channels| {
                    probe.needs_reopen(channels).then_some(probe.min_pull)
                });
                continue;
            }
            if ready && state.epoch != *epoch {
                *epoch = state.epoch;
                *pacer = Pacer::new(clock::now());
            }
            let rest = if ready {
                clock::until(pacer.due())
            } else {
                Some(Duration::from_secs(3600))
            };
            let Some(rest) = rest else { return true };
            state = self
                .changed
                .wait_timeout(state, rest)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The Mac's output device is another one now.
    fn open_again<'a>(
        &'a self,
        state: MutexGuard<'a, State>,
        probe: impl FnOnce(usize) -> Option<u32>,
    ) -> MutexGuard<'a, State> {
        let Some(ring) = state.output.as_ref().map(|o| o.ring.clone()) else {
            return state;
        };
        let epoch = state.epoch;
        drop(state);
        let Some(min_pull) = probe(ring.channels()) else {
            return self.state();
        };
        let new = Output::open(
            self.output,
            ring.channels(),
            ring.rate(),
            self.stats.clone(),
            min_pull,
        );
        let mut state = self.state();
        if state.epoch != epoch || state.quit {
            drop(state);
            drop(new);
            return self.state();
        }
        match new {
            Ok(new) => {
                let old = state.output.replace(new);
                state.epoch += 1;
                drop(state);
                drop(old);
                return self.state();
            }
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "sound: {e}");
                if let Some(output) = &mut state.output {
                    output.keep();
                }
            }
        }
        state
    }

    /// Calls the game about a voice.
    ///
    /// # Safety
    /// `ctx` is the mixer's and the thread holds the turn.
    unsafe fn tell(
        &self,
        ctx: *mut GuestCtx,
        id: VoiceId,
        callback: u64,
        slot: (u64, &str),
        args: &[u64],
    ) {
        if callback == 0 {
            return;
        }
        self.state().busy = Some(id);
        let _busy = Busy(self);
        // SAFETY: the caller's promise; the game gave this object when it made the voice.
        unsafe { method(&self.services, ctx, callback, slot, args) };
    }

    /// # Safety
    /// As for [`tell`](Self::tell).
    unsafe fn tell_event(&self, ctx: *mut GuestCtx, id: VoiceId, callback: u64, event: Event) {
        let (slot, context) = match event {
            Event::StreamEnd => ((2, "IXAudio2VoiceCallback::OnStreamEnd"), None),
            Event::BufferStart(c) => ((3, "IXAudio2VoiceCallback::OnBufferStart"), Some(c)),
            Event::BufferEnd(c) => ((4, "IXAudio2VoiceCallback::OnBufferEnd"), Some(c)),
            Event::LoopEnd(c) => ((5, "IXAudio2VoiceCallback::OnLoopEnd"), Some(c)),
        };
        // SAFETY: the caller's promise.
        unsafe { self.tell(ctx, id, callback, slot, context.as_slice()) };
    }

    /// Mixes one pass into `mixer.out` and the ring. False if there is nothing to mix for.
    ///
    /// # Safety
    /// `ctx` is this thread's and the thread holds the turn. One thread at a time.
    pub unsafe fn pass(&self, ctx: *mut GuestCtx, mixer: &mut Mixer) -> bool {
        let began = clock::now();
        mixer.effects_ns = 0;
        let callbacks = {
            let state = self.state();
            if !state.running || state.master.is_none() {
                return false;
            }
            mixer.callbacks.clone_from(&state.engine_callbacks);
            std::mem::take(&mut mixer.callbacks)
        };
        let engine = |slot| {
            for &callback in &callbacks {
                // SAFETY: the caller's promise; the game registered the object.
                unsafe { method(&self.services, ctx, callback, slot, &[]) };
            }
        };
        engine((0, "IXAudio2EngineCallback::OnProcessingPassStart"));
        for kind in [VoiceKind::Source, VoiceKind::Submix, VoiceKind::Master] {
            let mut ids = std::mem::take(&mut mixer.ids);
            {
                let state = self.state();
                ids.clear();
                ids.extend(
                    state
                        .ids()
                        .filter(|(_, v)| v.kind == kind)
                        .map(|(id, v)| (v.stage, id)),
                );
                // Preserve slot order at equal stages without stable sort's scratch allocation.
                ids.sort_unstable_by_key(|(stage, id)| (*stage, id.index));
            }
            for &(_, id) in &ids {
                // SAFETY: the caller's promise.
                unsafe {
                    match kind {
                        VoiceKind::Source => self.mix_source(ctx, mixer, id),
                        _ => self.mix_bus(ctx, mixer, id),
                    }
                }
            }
            mixer.ids = ids;
        }
        engine((1, "IXAudio2EngineCallback::OnProcessingPassEnd"));
        mixer.callbacks = callbacks;
        if let Some(output) = &self.state().output {
            // A full ring means that the device has stopped asking. The game's sounds go on all the same.
            output.ring.push(&mixer.out);
        }
        self.stats.pass(clock::now() - began, mixer.effects_ns);
        true
    }

    /// # Safety
    /// As for [`pass`](Self::pass).
    unsafe fn mix_source(&self, ctx: *mut GuestCtx, mixer: &mut Mixer, id: VoiceId) {
        // Buffers the game has thrown away are reported even if the voice stands still.
        loop {
            let mut state = self.state();
            let Some(voice) = state.voice(id) else { return };
            let callback = voice.callback;
            let Some(event) = voice.source.as_mut().and_then(Source::next_event) else {
                break;
            };
            drop(state);
            // SAFETY: the caller's promise.
            unsafe { self.tell_event(ctx, id, callback, event) };
        }
        let (running, channels, frames, pitch, need, callback, missing) = {
            let mut state = self.state();
            let master = state.master;
            let Some(voice) = state.voice(id) else { return };
            if !voice.running && voice.tail.is_none() {
                return;
            }
            let target = voice.sends.first().map(|s| s.to).or(master);
            let Some(rate) = target.and_then(|to| state.voice(to)).map(|v| v.rate) else {
                return;
            };
            let Some(voice) = state.voice(id) else { return };
            let Some(source) = &mut voice.source else {
                return;
            };
            let frames = (rate / PASSES_A_SECOND) as usize;
            let pitch = step(voice.rate, voice.ratio, rate);
            let need = source.needed(pitch, frames);
            let missing = source.missing_bytes(need);
            if voice.running {
                source.begin(&mut mixer.input);
            }
            (
                voice.running,
                voice.channels,
                frames,
                pitch,
                need,
                voice.callback,
                missing,
            )
        };
        // SAFETY: the caller's promise, here and below.
        if running {
            unsafe { self.tell(ctx, id, callback, PASS_START, &[missing.into()]) };
            loop {
                let fetched = {
                    let mut state = self.state();
                    let Some(source) = state.voice(id).and_then(|v| v.source.as_mut()) else {
                        return;
                    };
                    unsafe { source.fetch(&mut mixer.input, need) }
                };
                match fetched {
                    Fetch::Tell(event) => unsafe { self.tell_event(ctx, id, callback, event) },
                    Fetch::Full | Fetch::Empty => break,
                }
            }
        }
        mixer.sound.clear();
        mixer.sound.resize(frames * channels, 0.0);
        let mut silent = !running;
        {
            let mut state = self.state();
            let Some(voice) = state.voice(id) else { return };
            if let Some(source) = voice.source.as_mut().filter(|_| running) {
                silent = mixer.input.is_empty();
                source.resample(&mixer.input, pitch, &mut mixer.sound);
            }
            if voice.flags & USE_FILTER != 0 {
                voice.filter.run(&mut mixer.sound, channels);
            }
        }
        // SAFETY: the caller's promise.
        if let Some(silent) = unsafe { self.run_effects(ctx, mixer, id, silent) } {
            let mut state = self.state();
            if let Some(voice) = state.voice(id)
                && let Some(passes) = &mut voice.tail
            {
                *passes = if silent { *passes + 1 } else { 0 };
                if *passes >= TAIL_OVER {
                    voice.tail = None;
                }
            }
            state.send(mixer, id, silent);
        }
        if running {
            // SAFETY: the caller's promise.
            unsafe { self.tell(ctx, id, callback, PASS_END, &[]) };
        }
    }

    /// A submix or the last voice: what others sent, its effects, and on.
    ///
    /// # Safety
    /// As for [`pass`](Self::pass).
    unsafe fn mix_bus(&self, ctx: *mut GuestCtx, mixer: &mut Mixer, id: VoiceId) {
        let silent = {
            let mut state = self.state();
            let Some(voice) = state.voice(id) else { return };
            std::mem::swap(&mut voice.bus, &mut mixer.sound);
            voice.bus.clear();
            let silent = mixer.sound.is_empty();
            if silent {
                let frames = (voice.rate / PASSES_A_SECOND) as usize;
                mixer.sound.resize(frames * voice.channels, 0.0);
            }
            if voice.flags & USE_FILTER != 0 {
                voice.filter.run(&mut mixer.sound, voice.channels);
            }
            silent
        };
        // SAFETY: the caller's promise.
        let Some(silent) = (unsafe { self.run_effects(ctx, mixer, id, silent) }) else {
            return;
        };
        let mut state = self.state();
        state.send(mixer, id, silent);
    }

    /// Runs `mixer.sound` through the voice's effects. Gives back whether it is silent, or `None` if the voice is gone.
    ///
    /// # Safety
    /// As for [`pass`](Self::pass).
    unsafe fn run_effects(
        &self,
        ctx: *mut GuestCtx,
        mixer: &mut Mixer,
        id: VoiceId,
        mut silent: bool,
    ) -> Option<bool> {
        for n in 0.. {
            let effect = {
                let mut state = self.state();
                let Some(effect) = state.voice(id)?.effects.get_mut(n) else {
                    break;
                };
                let waiting = std::mem::take(&mut effect.waiting);
                match &effect.kind {
                    Kind::Reverb { reverb, .. } => {
                        let mut reverb = lock(reverb);
                        for bytes in waiting {
                            // SAFETY: `Effect::settings` checked the size and the values.
                            if let Some(settings) = unsafe { Settings::read(bytes.as_ptr() as u64) }
                            {
                                reverb.set(settings);
                            }
                        }
                        if effect.enabled {
                            reverb.run(&mixer.sound, effect.from, &mut mixer.spare, effect.to);
                            silent = silent && mixer.spare.iter().all(|s| s.abs() < 1e-5);
                        } else {
                            let frames = mixer.sound.len() / effect.from;
                            mixer.spare.clear();
                            mixer.spare.resize(frames * effect.to, 0.0);
                            let levels = default_levels(effect.from, effect.to);
                            mix(
                                &mixer.sound,
                                effect.from,
                                &mut mixer.spare,
                                effect.to,
                                &levels,
                                &levels,
                            );
                        }
                        std::mem::swap(&mut mixer.sound, &mut mixer.spare);
                        continue;
                    }
                    &Kind::Game {
                        object,
                        parameters,
                        in_place,
                    } => {
                        let (enabled, from, to) = (effect.enabled, effect.from, effect.to);
                        state.busy = Some(id);
                        GameEffect {
                            object,
                            parameters,
                            in_place,
                            enabled,
                            from,
                            to,
                            waiting,
                        }
                    }
                }
            };
            let _busy = Busy(self);
            let buffers = [self.memory + BUFFERS, self.memory + BUFFERS + SOUND_BYTES];
            // SAFETY: the caller's promise; the voice cannot let the effect go while we are busy with it.
            let (quiet, took) =
                unsafe { effect.process(&self.services, ctx, buffers, &mut mixer.sound, silent) };
            silent = quiet || (silent && mixer.sound.iter().all(|s| s.abs() < 1e-5));
            mixer.effects_ns += took;
        }
        Some(silent)
    }
}

impl State {
    /// Sends `mixer.sound`, the finished sound of a voice, on with its levels.
    fn send(&mut self, mixer: &mut Mixer, id: VoiceId, silent: bool) {
        // Out of its place for a moment, so that its targets can be reached.
        let Some(mut voice) = self.slots[id.index as usize].voice.take() else {
            return;
        };
        let channels = voice.out_channels();
        let frames = mixer.sound.len() / channels;
        if voice.kind == VoiceKind::Master {
            mixer.out.clear();
            mixer.out.resize(mixer.sound.len(), 0.0);
            let mut levels = [0.0; MOST_CHANNELS * MOST_CHANNELS];
            let len = channels * channels;
            for (n, level) in voice.channel_volumes.iter().enumerate() {
                levels[n * (channels + 1)] = level * voice.volume;
            }
            let before = voice.before.replace(levels).unwrap_or(levels);
            mix(
                &mixer.sound,
                channels,
                &mut mixer.out,
                channels,
                &before[..len],
                &levels[..len],
            );
        }
        let mut changed = false;
        for send in &mut voice.sends {
            let Some(target) = self.voice(send.to) else {
                continue;
            };
            let wanted = (target.rate / PASSES_A_SECOND) as usize;
            let mut levels = [0.0; MOST_CHANNELS * MOST_CHANNELS];
            let len = send.levels.len();
            for (n, &level) in send.levels.iter().enumerate() {
                levels[n] = level * voice.volume * voice.channel_volumes[n % channels];
            }
            let before = send.before.replace(levels).unwrap_or(levels);
            // Rate and filter remember the last pass, so silence goes through them too.
            if wanted != frames && !changed {
                voice
                    .change
                    .run(&mixer.sound, channels, &mut mixer.spare, wanted);
                changed = true;
            }
            let mut sound = if wanted == frames {
                &mixer.sound
            } else {
                &mixer.spare
            };
            if let Some(filter) = &mut send.filter {
                mixer.filtered.clone_from(sound);
                filter.run(&mut mixer.filtered, channels);
                sound = &mixer.filtered;
            }
            if silent && !changed && send.filter.is_none() {
                continue;
            }
            if target.bus.is_empty() {
                target.bus.resize(wanted * target.channels, 0.0);
            }
            mix(
                sound,
                channels,
                &mut target.bus,
                target.channels,
                &before[..len],
                &levels[..len],
            );
        }
        self.slots[id.index as usize].voice = Some(voice);
    }
}

fn objects(first: u64) -> Vec<u64> {
    // The last one is given out first.
    (0..OBJECTS_A_BLOCK)
        .rev()
        .map(|n| first + n * OBJECT_BYTES)
        .collect()
}

host_fn! {
    /// The mixer's thread. It starts with the turn, as every game thread.
    fn mixer_main[ctx](engine: u64) -> u32 {
        // SAFETY: the share `start_mixer` made for this thread.
        let engine = unsafe { Arc::from_raw(engine as *const Engine) };
        let turns = engine.services.turns;
        if !clock::wake_me_on_time() {
            let _ = writeln!(std::io::stderr(), "sound: macOS refused the class of sound threads; sound may come late");
        }
        let (mut mixer, mut pacer, mut epoch) = (Mixer::default(), Pacer::new(clock::now()), 0);
        while blocking(turns, || engine.wait_for_pass(&mut pacer, &mut epoch)) {
            // SAFETY: this thread's registers, and it has the turn.
            unsafe { engine.pass(ctx, &mut mixer) };
            let ring = engine.state().output.as_ref().map(|o| o.ring.clone());
            if let Some(ring) = ring {
                pacer.passed(clock::now(), &ring);
            }
        }
        0
    }
}

const _: () = assert!(PASS == 10_000_000);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Rig, slot};

    #[test]
    fn destroy_rechecks_the_id_after_a_slot_is_reused() {
        let mut rig = Rig::new(2);
        let voice = rig.submix(2, 48000, 0, 0, 0).unwrap();
        let (engine, old) = unsafe { Engine::find(voice, "test") };
        rig.err(voice, slot::DESTROY, &[]);
        let next = rig.submix(2, 48000, 0, 0, 0).unwrap();
        let (_, fresh) = unsafe { Engine::find(next, "test") };
        assert_eq!(old.index, fresh.index);
        assert_ne!(old.generation, fresh.generation);
        unsafe { engine.destroy(rig.game.ctx(), old) };
        assert!(engine.state().voice(fresh).is_some());
        rig.finish();
    }

    #[test]
    fn reopening_drops_state_while_probing_and_refuses_stale_outputs() {
        let rig = Rig::new(2);
        let (engine, _) = unsafe { Engine::find(rig.engine, "test") };
        let before = engine.state().output.as_ref().unwrap().ring.clone();
        let state = engine.open_again(engine.state(), |_| {
            let mut state = engine
                .state
                .try_lock()
                .expect("device query holds no game mutex");
            state.epoch += 1;
            Some(1024)
        });
        assert!(Arc::ptr_eq(&state.output.as_ref().unwrap().ring, &before));
        drop(state);
        rig.finish();
    }
}
