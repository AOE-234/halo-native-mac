//! What Halo 3: ODST and Halo: Reach want from Windows and Direct3D that Halo 3 does not. For the app and for
//! `bin/boot_odst_reach.rs`.
use hn_abi::{
    HostFunction, ImageLoader, hooks::call_guest_at, loud_stop, services::GraphicsObjects,
};
use hn_image::Loader;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

/// `CoCreateInstance` for these two games. When a film is over, Bink looks for a sound system of its own and asks for
/// XAudio 2.7, which is not installed. That is Windows' answer then, and Bink goes on without one.
pub mod old_sound {
    use super::*;
    use hn_abi::{GuestFn, call_guest, host_fn};

    const DLL: &str = "ole32.dll";
    const NAME: &str = "CoCreateInstance";
    /// {5a508685-a254-4fba-9b82-9a24b00306af}
    const XAUDIO_2_7: [u8; 16] = [
        0x85, 0x86, 0x50, 0x5a, 0x54, 0xa2, 0xba, 0x4f, 0x9b, 0x82, 0x9a, 0x24, 0xb0, 0x03, 0x06,
        0xaf,
    ];
    const NOT_REGISTERED: u32 = 0x8004_0154;
    static OTHERS: OnceLock<GuestFn> = OnceLock::new();

    host_fn! {
        fn CoCreateInstance[ctx](class: *const [u8; 16], outer: u64, place: u32, kind: u64, out: *mut u64) -> u32 {
            // SAFETY: the game's own arguments; the registers of this thread.
            unsafe {
                if class.read_unaligned() == XAUDIO_2_7 {
                    out.write_unaligned(0);
                    return NOT_REGISTERED;
                }
                let Some(&others) = OTHERS.get() else {
                    loud_stop("CoCreateInstance before old_sound::provide")
                };
                call_guest(ctx, others, &[class as u64, outer, place.into(), kind, out as u64]) as u32
            }
        }
    }
    pub fn provide(there: &[HostFunction]) {
        let Some(others) = there.iter().find(|f| f.name == NAME) else {
            loud_stop("hn-win32 has no CoCreateInstance")
        };
        OTHERS.get_or_init(|| others.call);
        hn_win32::provide(&[HostFunction {
            dll: DLL,
            name: NAME,
            call: CoCreateInstance,
            finished: true,
        }]);
    }
}

/// `GetTickCount` for these two games. Reach's drawing thread waits up to 66 ms for the next picture by asking for the
/// time and looking again (0x33003), and nothing else. The converter gives way in wait loops, but does not take this for
/// one, because it calls a function. So the thread that makes the picture got only the scraps of the turn: 20 to 40
/// pictures a second. A thread that asks again at once is waiting, and gives way here.
pub mod clock_loops {
    use super::*;
    use hn_abi::{GuestFn, call_guest, host_fn};
    use std::cell::Cell;

    const NAME: &str = "GetTickCount";
    /// Two looks of a wait loop are closer together than this.
    const AT_ONCE: Duration = Duration::from_micros(5);
    static OTHERS: OnceLock<GuestFn> = OnceLock::new();
    thread_local! {
        /// When this thread asked last.
        static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    host_fn! {
        fn GetTickCount[ctx]() -> u32 {
            if ASKED.get().is_some_and(|then| then.elapsed() < AT_ONCE) {
                hn_turn::solo_yield();
            }
            ASKED.set(Some(Instant::now()));
            let Some(&others) = OTHERS.get() else {
                loud_stop("GetTickCount before clock_loops::provide")
            };
            // SAFETY: the registers of this thread.
            unsafe { call_guest(ctx, others, &[]) as u32 }
        }
    }
    pub fn provide(there: &[HostFunction]) {
        let Some(others) = there.iter().find(|f| f.name == NAME) else {
            loud_stop("hn-win32 has no GetTickCount")
        };
        OTHERS.get_or_init(|| others.call);
        hn_win32::provide(&[HostFunction {
            dll: others.dll,
            name: NAME,
            call: GetTickCount,
            finished: true,
        }]);
    }
}

/// What these two games ask Direct3D that Halo 3 does not, and `hn-d3d11` therefore stops at. Put into its method tables
/// once, before the engine starts.
pub mod direct3d {
    use super::*;
    use hn_abi::host_fn;

    const S_OK: u32 = 0;
    const OPTIONS: u32 = 5;
    /// Fourteen yes or no answers, and the places of the two that are yes.
    const OPTIONS_SIZE: u32 = 56;
    const KEEP_WRITING_CONSTANTS: usize = 8;
    const KEEP_WRITING_SHADER_BUFFERS: usize = 9;

    host_fn! {
        /// Both games ask once if a buffer that shaders read can be mapped without throwing its contents away. In
        /// `hn-d3d11` every dynamic buffer can. The other answers are about Direct3D 11.1, which it does not have.
        fn CheckFeatureSupport(_this: u64, feature: u32, out: *mut u32, size: u32) -> u32 {
            if feature != OPTIONS || size != OPTIONS_SIZE || out.is_null() {
                loud_stop(&format!("CheckFeatureSupport: feature {feature}, {size} bytes"));
            }
            let mut answers = [0u32; OPTIONS_SIZE as usize / 4];
            answers[KEEP_WRITING_CONSTANTS] = 1;
            answers[KEEP_WRITING_SHADER_BUFFERS] = 1;
            // SAFETY: the engine's own structure of this size.
            unsafe { out.cast::<[u32; OPTIONS_SIZE as usize / 4]>().write_unaligned(answers) };
            S_OK
        }
    }

    host_fn! {
        /// The picture is never handed to a screen of its own, as `GetDesc` says too.
        fn GetFullscreenState(_this: u64, out: *mut u32, output: *mut u64) -> u32 {
            // SAFETY: the engine's own places, or null.
            unsafe {
                if !out.is_null() {
                    out.write_unaligned(0);
                }
                if !output.is_null() {
                    output.write_unaligned(0);
                }
            }
            S_OK
        }
    }

    const fn method(name: &'static str, call: hn_abi::GuestFn) -> HostFunction {
        HostFunction {
            dll: "d3d11.dll",
            name,
            call,
            finished: true,
        }
    }
    static DEVICE: HostFunction = method("ID3D11Device::CheckFeatureSupport", CheckFeatureSupport);
    static SWAP_CHAIN: HostFunction =
        method("IDXGISwapChain::GetFullscreenState", GetFullscreenState);

    /// The Direct3D 11.1 names of the device and its context, as they lie in memory. Reach draws nothing without them,
    /// but calls none of their new methods.
    const DEVICE1: u128 = u128::from_le_bytes([
        0x29, 0xfb, 0x4b, 0xa0, 0xef, 0x08, 0xd6, 0x43, 0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6,
        0x86,
    ]);
    const CONTEXT1: u128 = u128::from_le_bytes([
        0xaa, 0x6f, 0x2c, 0xbb, 0xfb, 0xb5, 0x82, 0x40, 0x8e, 0x6b, 0x38, 0x8b, 0x8c, 0xfa, 0x90,
        0xe1,
    ]);
    const ADD_REF: usize = 1;
    /// `hn-d3d11`'s own `QueryInterface`, the same for every object.
    static ASK: OnceLock<u64> = OnceLock::new();
    /// The device and its context.
    static NEWER_ONES: OnceLock<[u64; 2]> = OnceLock::new();
    host_fn! {
        fn QueryInterface[ctx](this: u64, wanted: *const u128, out: *mut u64) -> u32 {
            // SAFETY: the engine's own arguments, for an object of `hn-d3d11`.
            unsafe {
                let of = NEWER_ONES.get().and_then(|o| o.iter().position(|&o| o == this));
                let newer = of.map(|n| [DEVICE1, CONTEXT1][n]);
                if !wanted.is_null() && !out.is_null() && newer == Some(wanted.read_unaligned()) {
                    let table = (this as *const *const u64).read();
                    call_guest_at(ctx, table.add(ADD_REF).read(), &[this]);
                    out.write_unaligned(this);
                    return S_OK;
                }
                let ask = ASK.get().unwrap_or_else(|| loud_stop("QueryInterface before direct3d::add"));
                call_guest_at(ctx, *ask, &[this, wanted as u64, out as u64]) as u32
            }
        }
    }
    host_fn! {
        fn NewerMethod(this: u64) {
            loud_stop(&format!("a method that is only in Direct3D 11.1 was called on {this:#x}"))
        }
    }
    static ASKED: HostFunction = method("ID3D11DeviceChild::QueryInterface", QueryInterface);
    static NEWER: HostFunction = method("ID3D11Device1::(new method)", NewerMethod);
    /// How many methods 11.0 has, and how many 11.1 adds: device, context.
    const METHODS: [(usize, usize); 2] = [(43, 7), (115, 19)];

    /// Gives the device and its context a longer method table, whose new methods stop.
    fn add_newer(objects: &GraphicsObjects) {
        NEWER_ONES.get_or_init(|| [objects.device, objects.context]);
        for (object, (old, new)) in [objects.device, objects.context].into_iter().zip(METHODS) {
            // SAFETY: an object of Direct3D starts with the address of its method table, which has `old` methods. The
            // longer one is never freed.
            unsafe {
                let place = object as *mut *const u64;
                let mut table = std::slice::from_raw_parts(place.read(), old).to_vec();
                ASK.get_or_init(|| table[0]);
                table[0] = Loader.address_of(&ASKED);
                table.resize(old + new, Loader.address_of(&NEWER));
                place.write(table.leak().as_ptr());
            }
        }
    }

    /// Once, with the turn, before the engine starts.
    pub fn add(objects: &GraphicsObjects, newer: bool) {
        if newer {
            add_newer(objects);
        }
        for (object, slot, function) in [
            (objects.device, 33, &DEVICE),
            (objects.swap_chain, 11, &SWAP_CHAIN),
        ] {
            // SAFETY: an object of Direct3D starts with the address of its method table, which is ordinary game memory
            // that hn-d3d11 made with room for every method.
            unsafe {
                let table = (object as *const *mut u64).read();
                table.add(slot).write(Loader.address_of(function));
            }
        }
    }
}
