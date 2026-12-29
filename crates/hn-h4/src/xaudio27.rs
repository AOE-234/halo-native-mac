//! XAudio 2.7, which the engine gets from Windows by its class number, on top of `hn-audio`'s XAudio 2.9.
//!
//! The two versions differ in little: 2.7's engine object has three methods more (`GetDeviceCount`,
//! `GetDeviceDetails`, `Initialize`), its `CreateMasteringVoice` takes a device number, its voices tell 12 bytes about
//! themselves instead of 16, and `GetState` has no flags. So the engine object gets a method table of its own, whose
//! other places hold `hn-audio`'s own functions, and each voice table gets the two changed methods. A voice is still
//! `hn-audio`'s voice, so send lists and callbacks need no translation.
use hn_abi::{GuestCtx, GuestFn, HostFunction, call_guest, host_fn, loud_stop, memory::Protection};
use hn_audio::{AudioServices, XAUDIO2_9REDIST, hresult};
use std::sync::OnceLock;

/// `{5A508685-A254-4FBA-9B82-9A24B00306AF}`, as it lies in memory.
pub const CLSID_XAUDIO2: [u8; 16] = [
    0x85, 0x86, 0x50, 0x5a, 0x54, 0xa2, 0xba, 0x4f, 0x9b, 0x82, 0x9a, 0x24, 0xb0, 0x03, 0x06, 0xaf,
];
/// The debugging build of the same: `{DB05EA35-0329-4D4B-A53A-6DEAD03D3852}`.
pub const CLSID_XAUDIO2_DEBUG: [u8; 16] = [
    0x35, 0xea, 0x05, 0xdb, 0x29, 0x03, 0x4b, 0x4d, 0xa5, 0x3a, 0x6d, 0xea, 0xd0, 0x3d, 0x38, 0x52,
];
/// `{8BCF1F58-9FE7-4583-8AC6-E2ADC465C8BB}`.
pub const IID_IXAUDIO2: [u8; 16] = [
    0x58, 0x1f, 0xcf, 0x8b, 0xe7, 0x9f, 0x83, 0x45, 0x8a, 0xc6, 0xe2, 0xad, 0xc4, 0x65, 0xc8, 0xbb,
];
/// DirectSound, `{3901CC3F-84B5-4FA4-BA35-AA8172B8A09B}`: the engine's second way to sound, when XAudio has no output.
pub const CLSID_DIRECTSOUND: [u8; 16] = [
    0x3f, 0xcc, 0x01, 0x39, 0xb5, 0x84, 0xa4, 0x4f, 0xba, 0x35, 0xaa, 0x81, 0x72, 0xb8, 0xa0, 0x9b,
];
pub const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

/// `XAUDIO2_DEVICE_DETAILS`: two names of 256 characters, a role and a `WAVEFORMATEXTENSIBLE`, packed.
pub const DEVICE_DETAILS: usize = 1068;

/// Places in the 2.9 engine table.
mod old {
    pub const ADD_REF: usize = 1;
    pub const SOURCE: usize = 5;
    pub const SUBMIX: usize = 6;
    pub const MASTER: usize = 7;
    pub const PLACES: usize = 13;
}
/// Places in the voice tables that differ.
const DETAILS: u64 = 0;
const STATE: u64 = 25;

#[derive(Clone, Copy)]
struct Originals {
    add_ref: GuestFn,
    source: GuestFn,
    submix: GuestFn,
    master: GuestFn,
}

struct Adapter {
    services: AudioServices,
    /// Our engine table and the functions it forwards to, made from the first engine.
    table: OnceLock<(u64, Originals)>,
    /// `GetVoiceDetails` and `GetState` of 2.9, seen in the first voices.
    details: OnceLock<GuestFn>,
    state: OnceLock<GuestFn>,
    /// Windows' own `CoCreateInstance`, for every other class.
    other_classes: Option<HostFunction>,
}
static ADAPTER: OnceLock<Adapter> = OnceLock::new();

fn adapter() -> &'static Adapter {
    match ADAPTER.get() {
        Some(adapter) => adapter,
        None => loud_stop("XAudio 2.7 was asked for before the app installed it"),
    }
}

/// Puts [`CoCreateInstance`] in Windows' place. Call once, after `XAudioHost::install` and before any image is loaded.
pub fn install(services: AudioServices) {
    let other_classes = hn_win32::all_functions()
        .into_iter()
        .find(|f| f.name == "CoCreateInstance");
    let made = ADAPTER.set(Adapter {
        services,
        table: OnceLock::new(),
        details: OnceLock::new(),
        state: OnceLock::new(),
        other_classes,
    });
    if made.is_err() {
        loud_stop("XAudio 2.7 is installed already");
    }
    hn_win32::provide(OLE32);
}

pub static OLE32: &[HostFunction] = hn_abi::host_table! { "ole32.dll": CoCreateInstance };

fn method(name: &'static str, call: GuestFn) -> HostFunction {
    HostFunction {
        dll: "XAudio2_7.dll",
        name,
        call,
        finished: true,
    }
}

impl Adapter {
    fn function_at(&self, target: u64) -> GuestFn {
        match self.services.images.function_at(target) {
            Some(function) => function,
            None => loud_stop(&format!("XAudio 2.7: no function at {target:#x}")),
        }
    }

    fn address(&self, name: &'static str, call: GuestFn) -> u64 {
        self.services.images.address_of(&method(name, call))
    }

    /// Makes our table from the engine's own, once.
    ///
    /// # Safety
    /// `engine` is a 2.9 engine object of `hn-audio`, or one that [`Adapter::wrap`] has changed.
    unsafe fn table(&self, engine: u64) -> &(u64, Originals) {
        self.table.get_or_init(|| {
            // SAFETY: the engine's table has 13 places.
            let old: [u64; old::PLACES] = unsafe { *(*(engine as *const u64) as *const _) };
            let originals = Originals {
                add_ref: self.function_at(old[old::ADD_REF]),
                source: self.function_at(old[old::SOURCE]),
                submix: self.function_at(old[old::SUBMIX]),
                master: self.function_at(old[old::MASTER]),
            };
            let block = self
                .services
                .windows
                .allocate(None, 1 << 14, Protection::ReadWrite);
            let table = match block {
                Ok(block) => block.address,
                Err(e) => loud_stop(&format!("XAudio 2.7: no memory: {e}")),
            };
            let places = [
                self.address("IXAudio2::QueryInterface", x_query),
                old[old::ADD_REF],
                old[2], // Release
                self.address("IXAudio2::GetDeviceCount", x_device_count),
                self.address("IXAudio2::GetDeviceDetails", x_device_details),
                self.address("IXAudio2::Initialize", x_initialize),
                old[3], // RegisterForCallbacks
                old[4], // UnregisterForCallbacks
                self.address("IXAudio2::CreateSourceVoice", x_source),
                self.address("IXAudio2::CreateSubmixVoice", x_submix),
                self.address("IXAudio2::CreateMasteringVoice", x_master),
                old[8],  // StartEngine
                old[9],  // StopEngine
                old[10], // CommitChanges
                old[11], // GetPerformanceData
                old[12], // SetDebugConfiguration
            ];
            // SAFETY: the new block has room.
            unsafe { *(table as *mut [u64; 16]) = places };
            (table, originals)
        })
    }

    /// Turns a new 2.9 engine object into a 2.7 one.
    ///
    /// # Safety
    /// `engine` is a new engine object of `hn-audio`, and the thread holds the turn.
    unsafe fn wrap(&self, engine: u64) {
        // SAFETY: the caller's promise; the object's first word is its table.
        unsafe {
            let table = self.table(engine).0;
            *(engine as *mut u64) = table;
        }
    }

    /// Gives a new voice's table the methods of 2.7.
    ///
    /// # Safety
    /// `voice` is a new voice of `hn-audio`, and the thread holds the turn.
    unsafe fn patch(&self, voice: u64, is_source: bool) {
        // SAFETY: the caller's promise. A voice's tables are `hn-audio`'s own game memory, which it never rewrites.
        unsafe {
            let table = *(voice as *const u64);
            let mine = self.address("IXAudio2Voice::GetVoiceDetails", x_details);
            let place = (table + 8 * DETAILS) as *mut u64;
            if *place != mine {
                self.details.get_or_init(|| self.function_at(*place));
                *place = mine;
            }
            if is_source {
                let mine = self.address("IXAudio2SourceVoice::GetState", x_state);
                let place = (table + 8 * STATE) as *mut u64;
                if *place != mine {
                    self.state.get_or_init(|| self.function_at(*place));
                    *place = mine;
                }
            }
        }
    }

    fn originals(&self) -> Originals {
        match self.table.get() {
            Some((_, originals)) => *originals,
            None => loud_stop("XAudio 2.7: a method without an engine"),
        }
    }
}

/// Turns a new engine object of `hn-audio` into a 2.7 one, after [`install`]. [`CoCreateInstance`] does this itself;
/// it is here for checks, which take the passes of an engine by hand.
///
/// # Safety
/// `engine` is a new engine object of `hn-audio`, and the thread holds the turn.
pub unsafe fn upgrade(engine: u64) {
    // SAFETY: the caller's promise.
    unsafe { adapter().wrap(engine) };
}

/// `XAudio2Create` and then [`Adapter::wrap`]: the address of a 2.7 engine in `out`.
///
/// # Safety
/// `ctx` is this thread's, the thread holds the turn, and `out` has 8 bytes.
unsafe fn create(ctx: *mut GuestCtx, out: u64) -> u32 {
    let adapter = adapter();
    let Some(make) = XAUDIO2_9REDIST.iter().find(|f| f.name == "XAudio2Create") else {
        loud_stop("XAudio 2.7: hn-audio has no XAudio2Create");
    };
    // SAFETY: the caller's promises.
    unsafe {
        let result = call_guest(ctx, make.call, &[out, 0, 1]) as u32;
        if result == hresult::OK {
            adapter.wrap(*(out as *const u64));
        }
        result
    }
}

host_fn! {
    /// `ole32.dll`'s: XAudio 2.7 here, a no for DirectSound, which there is none of, and every other class as before.
    /// The engine takes the no and goes on in silence.
    fn CoCreateInstance[ctx](class: u64, outer: u64, context: u32, interface: u64, out: u64) -> u32 {
        const NO_AGGREGATION: u32 = 0x8004_0110;
        const NOT_REGISTERED: u32 = 0x8004_0154;
        // SAFETY: the game's two class numbers, 16 bytes each.
        let read = |at: u64| (at != 0).then(|| unsafe { (at as *const [u8; 16]).read_unaligned() });
        let class_is = read(class);
        let ours = matches!(class_is, Some(CLSID_XAUDIO2 | CLSID_XAUDIO2_DEBUG));
        let refused = class_is == Some(CLSID_DIRECTSOUND);
        if !ours && !refused {
            let Some(other) = adapter().other_classes else {
                loud_stop("CoCreateInstance for an unknown class");
            };
            // SAFETY: the same arguments, as the game passed them.
            return unsafe {
                call_guest(ctx, other.call, &[class, outer, context.into(), interface, out]) as u32
            };
        }
        if out == 0 {
            return hresult::POINTER;
        }
        // SAFETY: the game's pointer.
        unsafe { (out as *mut u64).write_unaligned(0) };
        if refused {
            return NOT_REGISTERED;
        }
        if outer != 0 {
            return NO_AGGREGATION;
        }
        if !matches!(read(interface), Some(IID_IXAUDIO2 | IID_IUNKNOWN)) {
            return hresult::NO_INTERFACE;
        }
        // SAFETY: a host function's own registers, and the game holds the turn.
        unsafe { create(ctx, out) }
    }
}

host_fn! {
    fn x_query[ctx](this: u64, id: u64, out: u64) -> u32 {
        if id == 0 || out == 0 {
            return hresult::POINTER;
        }
        // SAFETY: the game's interface number.
        let id = unsafe { (id as *const [u8; 16]).read_unaligned() };
        let good = matches!(id, IID_IXAUDIO2 | IID_IUNKNOWN);
        // SAFETY: the game's pointer; `this` is our engine object.
        unsafe {
            (out as *mut u64).write_unaligned(if good { this } else { 0 });
            if good {
                call_guest(ctx, adapter().originals().add_ref, &[this]);
            }
        }
        if good { hresult::OK } else { hresult::NO_INTERFACE }
    }
}
host_fn! {
    fn x_device_count(_this: u64, out: u64) -> u32 {
        if out == 0 {
            return hresult::POINTER;
        }
        // SAFETY: the game's pointer.
        unsafe { (out as *mut u32).write_unaligned(1) };
        hresult::OK
    }
}
host_fn! {
    /// One device, the Mac's output, in stereo float at 48,000.
    fn x_device_details(_this: u64, index: u32, out: u64) -> u32 {
        if index != 0 || out == 0 {
            return hresult::INVALID_CALL;
        }
        let mut details = [0u8; DEVICE_DETAILS];
        for start in [0, 512] {
            for (n, letter) in "Speakers".encode_utf16().enumerate() {
                details[start + 2 * n..][..2].copy_from_slice(&letter.to_le_bytes());
            }
        }
        let mut put = |at: usize, bytes: &[u8]| details[at..at + bytes.len()].copy_from_slice(bytes);
        put(1024, &0xfu32.to_le_bytes()); // every kind of default device
        put(1028, &0xfffeu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
        put(1030, &2u16.to_le_bytes());
        put(1032, &48_000u32.to_le_bytes());
        put(1036, &384_000u32.to_le_bytes());
        put(1040, &8u16.to_le_bytes());
        put(1042, &32u16.to_le_bytes());
        put(1044, &22u16.to_le_bytes());
        put(1046, &32u16.to_le_bytes());
        put(1048, &3u32.to_le_bytes()); // front left and right
        // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        put(1052, &[3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
        // SAFETY: the game's structure.
        unsafe { (out as *mut [u8; DEVICE_DETAILS]).write_unaligned(details) };
        hresult::OK
    }
}
host_fn! {
    /// The engine is ready when it is made.
    fn x_initialize(_this: u64, _flags: u32, _processor: u32) -> u32 {
        hresult::OK
    }
}

/// Runs `function`, a maker of voices, on the registers as they are, then changes the new voice's table.
///
/// # Safety
/// `ctx` is as the game left it for this method.
unsafe fn voice(ctx: *mut GuestCtx, function: GuestFn, is_source: bool) {
    // SAFETY: the caller's promise. `function` ends the call as `ret` does, so this function must not.
    unsafe {
        let out = (*ctx).rdx;
        function(ctx);
        if (*ctx).rax as u32 == hresult::OK && out != 0 {
            adapter().patch(*(out as *const u64), is_source);
        }
    }
}

macro_rules! makers {
    ($($name:ident $original:ident $is_source:literal;)*) => {$(
        /// # Safety
        /// Called by game code only.
        unsafe extern "C-unwind" fn $name(ctx: *mut GuestCtx) {
            // SAFETY: the caller's promise.
            unsafe { voice(ctx, adapter().originals().$original, $is_source) }
        }
    )*};
}
// 2.7's extra arguments of `CreateMasteringVoice` lie where 2.9 ignores what it reads.
makers! {
    x_source source true;
    x_submix submix false;
    x_master master false;
}

host_fn! {
    /// 2.7: flags, channels, rate. 2.9 puts a second word of flags after the first.
    fn x_details[ctx](this: u64, out: u64) {
        let Some(&details) = adapter().details.get() else { loud_stop("XAudio 2.7: GetVoiceDetails") };
        // SAFETY: room on the game stack, below this call's frame, for the 16 bytes of 2.9.
        unsafe {
            let before = (*ctx).rsp;
            let room = (before - 32) & !15;
            (*ctx).rsp = room;
            call_guest(ctx, details, &[this, room]);
            let [flags, _, channels, rate] = *(room as *const [u32; 4]);
            (*ctx).rsp = before;
            (out as *mut [u32; 3]).write_unaligned([flags, channels, rate]);
        }
    }
}

/// `GetState` of 2.7 has no flags, so the register that 2.9 reads them from is set to 0.
///
/// # Safety
/// Called by game code only.
unsafe extern "C-unwind" fn x_state(ctx: *mut GuestCtx) {
    let Some(&state) = adapter().state.get() else {
        loud_stop("XAudio 2.7: GetState")
    };
    // SAFETY: the caller's promise; `state` ends the call.
    unsafe {
        (*ctx).r8 = 0;
        state(ctx);
    }
}
