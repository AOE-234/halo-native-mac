//! The parts of the app joined together: turns, controllers, sound, maths and mapped folders, as an engine reaches them.
mod game;

use game::{
    Game, TURNS, address, counts_as_intel, game, private_folder, put, real_time_period, set_up,
    word,
};
use hn_abi::{
    GuestCtx, TurnScheduler, Win32Host, Xmm, finish, hooks::hn_live_allocations, memory::THREADS,
    services::PadState,
};
use hn_win32::Windows;
use std::{
    ffi::{CStr, c_void},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering::SeqCst},
    },
};

const NONE: u64 = u64::MAX;

/// `LoadLibraryA`, then `GetProcAddress` by name, or by number for `#n`.
fn import(g: &Game, dll: &str, name: &str) -> u64 {
    let library = g.call("LoadLibraryA", &[g.text(dll)]);
    assert_ne!(library, 0, "{dll}: error {}", g.error());
    let wanted = match name.strip_prefix('#') {
        Some(number) => number.parse().expect("a number"),
        None => g.text(name),
    };
    let function = g.call("GetProcAddress", &[library, wanted]);
    assert_ne!(function, 0, "{dll}!{name}: error {}", g.error());
    function
}

#[test]
fn xinput_is_found_while_running() {
    game(|g| {
        let input = Arc::new(hn_input::Input::new());
        hn_input::xinput::install(input.clone());
        let state = g.call("calloc", &[2, 16]);
        for (n, dll) in ["xinput1_4.dll", "XINPUT9_1_0.dll"].into_iter().enumerate() {
            let [get, set] = ["XInputGetState", "XInputSetState"].map(|name| import(g, dll, name));
            input.publish(1, None);
            assert_eq!(g.call_at(get, &[1, state]), 1167, "not connected");
            let buttons = 0x1000 + n as u16;
            input.publish(
                1,
                Some(PadState {
                    buttons,
                    ..Default::default()
                }),
            );
            assert_eq!(g.call_at(get, &[1, state]), 0);
            assert_eq!(word(state) >> 32 & 0xffff, u64::from(buttons));
            assert_eq!(g.call_at(set, &[1, state]), 0);
        }
        // The older file is one of its own: it has no XInputEnable.
        let [new, old] =
            ["xinput1_4", "xinput9_1_0"].map(|dll| g.call("LoadLibraryA", &[g.text(dll)]));
        let name = g.text("XInputEnable");
        assert_ne!(g.call("GetProcAddress", &[new, name]), 0);
        assert_eq!(
            (g.call("GetProcAddress", &[old, name]), g.error()),
            (0, 127)
        );
    });
}

#[test]
fn direct_input_is_there_and_empty() {
    unsafe extern "C-unwind" fn never(_: *mut GuestCtx) {
        panic!("there is no device to tell of");
    }
    game(|g| {
        let create = import(g, "DINPUT8.dll", "DirectInput8Create");
        let (iid, out) = (g.call("calloc", &[2, 8]), g.call("calloc", &[1, 8]));
        // IDirectInput8A, as Halo 3 asks for it, then IDirectInput8W.
        for first in [0x4da2_483a_bf79_8030u64, 0x4da2_483a_bf79_8031] {
            put(iid, first);
            put(iid + 8, 0x0097_36ed_645d_99aa);
            assert_eq!(g.call_at(create, &[1, 0x800, iid, out, 0]), 0);
            let object = word(out);
            assert_eq!(g.method(object, 1, &[]), 2, "AddRef");
            assert_eq!((g.method(object, 0, &[iid, out]), word(out)), (0, object));
            assert_eq!(g.method(object, 2, &[]), 2, "Release");
            put(out, 7);
            let device = g.method(object, 3, &[iid, out, 0]);
            assert_eq!((device, word(out)), (0x8004_0154, 0), "CreateDevice");
            let see = address("never", never);
            assert_eq!(g.method(object, 4, &[4, see, 0, 1]), 0, "EnumDevices");
            assert_eq!(g.method(object, 5, &[iid]), 1, "GetDeviceStatus");
            assert_eq!(g.method(object, 7, &[1, 0x800]), 0, "Initialize");
            put(iid, 1);
            assert_eq!(
                (g.method(object, 0, &[iid, out]), word(out)),
                (0x8000_4002, 0)
            );
            assert_eq!([(); 2].map(|()| g.method(object, 2, &[])), [1, 0]);
        }
        let refused = [
            (0x800, iid, out, 0, 0x8000_4002),
            (0x800, 0, out, 0, 0x8000_4003),
            (0x800, iid, 0, 0, 0x8000_4003),
            (0x800, iid, out, 1, 0x8004_0110),
        ];
        for (version, iid, out, outer, why) in refused {
            assert_eq!(
                g.call_at(create, &[1, version, iid, out, outer]) as u32,
                why
            );
        }
        put(iid, 0x4da2_483a_bf79_8030);
        assert_eq!(
            g.call_at(create, &[1, 0x700, iid, out, 0]) as u32,
            0x8007_047E
        );
    });
}

/// Five engines hold FMOD only to unpack sound files. With a device they would open a second sound output.
#[test]
fn the_list_of_sound_devices_is_empty_for_games_that_do_not_ask() {
    game(|g| {
        let create = import(g, "ole32.dll", "CoCreateInstance");
        g.call_at(import(g, "ole32.dll", "CoInitializeEx"), &[0, 2]);
        let (ids, out) = (g.call("calloc", &[4, 8]), g.call("calloc", &[1, 8]));
        // MMDeviceEnumerator, then IMMDeviceEnumerator.
        for (n, half) in [
            0x467c_e52f_bcde_0395u64,
            0x2e69_9192_57c4_3d8e,
            0x4f35_9614_a956_64d2,
            0xe617_36b6_8dde_46a7,
        ]
        .into_iter()
        .enumerate()
        {
            put(ids + 8 * n as u64, half);
        }
        assert_eq!(g.call_at(create, &[ids, 0, 0x17, ids + 16, out]), 0);
        let list = word(out);
        assert_eq!(g.method(list, 4, &[0, 0, out]), 0x8007_0490, "to play");
        assert_eq!(word(out), 0);
        assert_eq!(g.method(list, 5, &[ids, out]), 0x8007_0490, "by its text");
        assert_eq!(g.method(list, 3, &[2, 1, out]), 0);
        let all = word(out);
        put(out, 9);
        assert_eq!((g.method(all, 3, &[out]), word(out) as u32), (0, 0));
    });
}

#[test]
fn parts_the_app_hands_in_are_found() {
    game(|g| {
        assert_eq!(
            g.call_at(import(g, "d3d11.dll", "D3D11CreateDevice"), &[]),
            0x1234
        );
        assert_eq!(
            g.call_at(import(g, "newpart.dll", "NewFunction"), &[]),
            0x5678
        );
    });
}

#[test]
fn all_maths_imports_of_halo_3_are_hn_maths() {
    let crt = "api-ms-win-crt-math-l1-1-0.dll";
    set_up();
    for wanted in hn_math::windows::CRT_MATH {
        let got = Windows.function(crt, wanted.name).expect(wanted.name);
        assert!(got.finished && got.call as usize == wanted.call as usize);
    }
    assert_eq!(hn_math::windows::CRT_MATH.len(), 23);
    game(|g| {
        // SAFETY: the running thread's registers.
        let call = |name: &str, x: f64, y: f64| unsafe {
            let function = import(g, crt, name);
            (*g.0).xmm[0] = Xmm::from_f64(x);
            (*g.0).xmm[1] = Xmm::from_f64(y);
            g.call_at(function, &[]);
            (*g.0).xmm[0].f64()
        };
        assert_eq!(call("pow", 2.0, 10.0), 1024.0);
        assert_eq!(
            call("sin", 0.5, 0.0).to_bits(),
            hn_math::double::sin(0.5).to_bits()
        );
        assert_eq!(g.call_at(import(g, crt, "_set_FMA3_enable"), &[1]), 0);
    });
}

#[test]
fn a_mapped_folder_goes_through_its_own_rules() {
    const READ: u64 = 0x8000_0000;
    const WRITE: u64 = 0x4000_0000;
    game(|g| {
        let private = private_folder();
        let count = g.call("calloc", &[1, 8]);
        let open = |path: &str, access: u64, how: u64| {
            g.call("CreateFileA", &[g.text(path), access, 0, 0, how, 0, 0])
        };
        // Folders and files, in any case and with either stroke.
        assert_eq!(
            g.call("CreateDirectoryA", &[g.text(r"C:\Couch\engine-3")]),
            1
        );
        assert!(private.join("engine-3").is_dir());
        let words = g.text("a saved game");
        let file = open(r"c:\couch\Engine-3\..\engine-3/one.sav", READ | WRITE, 2);
        assert_ne!(file, NONE, "error {}", g.error());
        assert_eq!(g.call("WriteFile", &[file, words, 12, count, 0]), 1);
        g.call("CloseHandle", &[file]);
        let saved = private.join("engine-3/one.sav");
        assert_eq!(std::fs::read(&saved).expect("saved"), b"a saved game");
        // The whole folder and a search in it.
        for folder in [r"C:\Couch", r"C:\Couch\", r"\\?\C:\Couch\engine-3"] {
            assert_eq!(g.call("GetFileAttributesA", &[g.text(folder)]) & 0x10, 0x10);
        }
        let found = g.call("calloc", &[1, 320]);
        let search = g.call(
            "FindFirstFileA",
            &[g.text(r"C:\Couch\engine-3\*.sav"), found],
        );
        assert_ne!(search, NONE, "error {}", g.error());
        // SAFETY: WIN32_FIND_DATAA has the name at 44.
        let name = unsafe { CStr::from_ptr((found + 44) as *const _) };
        assert_eq!(name, c"one.sav");
        g.call("FindClose", &[search]);
        // Out of it, by `..` or by a link, there is nothing to be had.
        let outside = game::user_folder().join("outside");
        std::fs::create_dir_all(&outside).expect("a folder");
        std::fs::write(outside.join("x"), "x").expect("a file");
        std::os::unix::fs::symlink(&outside, private.join("out")).expect("a link");
        for (access, how) in [(READ, 3), (WRITE, 2)] {
            assert_eq!((open(r"C:\Couch\out\x", access, how), g.error()), (NONE, 5));
        }
        let up = r"C:\Couch\..\Halo\new.txt";
        assert_eq!((open(up, WRITE, 2), g.error()), (NONE, 5));
        assert_ne!(open(r"C:\Couch\..\Halo\game.txt", READ, 3), NONE);
        // A name that only begins alike is an ordinary folder of C:.
        assert_eq!(g.call("CreateDirectoryA", &[g.text(r"C:\Couch2")]), 1);
        assert!(!private.join("2").exists() && game::user_folder().join("c/Couch2").is_dir());
        assert_eq!(
            g.call("DeleteFileA", &[g.text(r"C:\Couch\engine-3\one.sav")]),
            1
        );
        assert!(!saved.exists());
    });
}

// --- threads ---

/// Runs `call` as a thread of its own until it ends.
fn thread(g: &Game, name: &'static str, call: hn_abi::GuestFn, argument: u64) {
    let handle = g.call("CreateThread", &[0, 0, address(name, call), argument, 0, 0]);
    assert_ne!(handle, 0);
    assert_eq!(
        g.call("WaitForSingleObject", &[handle, 20_000]),
        0,
        "{name}"
    );
    assert_eq!(g.call("CloseHandle", &[handle]), 1);
}
fn seen(count: &AtomicU32) -> u32 {
    count.load(SeqCst)
}

static INTEL: AtomicU32 = AtomicU32::new(0);
unsafe extern "C-unwind" fn on_a_fiber(ctx: *mut GuestCtx) {
    // SAFETY: a game function's own registers.
    unsafe {
        INTEL.fetch_add(counts_as_intel().into(), SeqCst);
        Game(ctx).call("SwitchToFiber", &[(*ctx).rcx]);
    }
}
unsafe extern "C-unwind" fn float_rules(ctx: *mut GuestCtx) {
    let g = Game(ctx);
    let ok = |ctx: *mut GuestCtx| {
        // SAFETY: a game function's own registers.
        let on_game_stack = THREADS.contains(unsafe { &(*ctx).rsp });
        on_game_stack && hn_turn::has_signal_stack() && counts_as_intel()
    };
    INTEL.fetch_add(ok(ctx).into(), SeqCst);
    // Waiting, handing over, the C runtime's own float settings and a fiber all leave the rule alone.
    g.call("Sleep", &[1]);
    let reset = import(&g, "api-ms-win-crt-runtime-l1-1-0.dll", "_fpreset");
    g.call_at(reset, &[]);
    let main = g.call("ConvertThreadToFiber", &[0]);
    let fiber = g.call("CreateFiber", &[0, address("on_a_fiber", on_a_fiber), main]);
    g.call("SwitchToFiber", &[fiber]);
    g.call("DeleteFiber", &[fiber]);
    INTEL.fetch_add(ok(ctx).into(), SeqCst);
    // SAFETY: as above.
    unsafe { finish(ctx, 0u32) }
}
#[test]
fn every_thread_and_fiber_counts_as_intel_does() {
    // A thread of the app is the same from its adoption on, whatever it was before.
    game(|g| {
        assert!(counts_as_intel());
        for _ in 0..8 {
            thread(g, "float_rules", float_rules, 0);
        }
        assert_eq!(seen(&INTEL), 24);
    });
}

static ENDS: AtomicU32 = AtomicU32::new(0);
unsafe extern "C-unwind" fn ends_early(ctx: *mut GuestCtx) {
    ENDS.fetch_add(1, SeqCst);
    // SAFETY: a game function's own registers.
    let how = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    unsafe extern "C-unwind" fn fiber(ctx: *mut GuestCtx) {
        ENDS.fetch_add(1, SeqCst);
        // SAFETY: as above. The argument: 1 `ExitThread`, 2 the fiber deletes itself, 3 its function returns.
        unsafe {
            let g = Game(ctx);
            match (*ctx).rcx {
                1 => g.call("ExitThread", &[5]),
                2 => g.call("DeleteFiber", &[word((*ctx).gs_base + 0x20)]),
                _ => return finish(ctx, 0u32),
            };
        }
        ENDS.fetch_add(100, SeqCst);
    }
    if how == 0 {
        g.call("ExitThread", &[7]);
    } else {
        g.call("ConvertThreadToFiber", &[0]);
        let next = g.call("CreateFiber", &[0, address("fiber", fiber), how]);
        g.call("SwitchToFiber", &[next]);
    }
    ENDS.fetch_add(100, SeqCst);
}
#[test]
fn a_thread_ends_at_once_from_anywhere() {
    fn live() -> usize {
        unsafe extern "C-unwind" fn see(
            count: *mut c_void,
            _: *const hn_abi::memory::LiveAllocation,
        ) {
            // SAFETY: `live`'s own number.
            unsafe { *count.cast::<usize>() += 1 };
        }
        let mut count = 0usize;
        // SAFETY: `see` with its own number.
        unsafe { hn_live_allocations(see, (&raw mut count).cast()) };
        count
    }
    game(|g| {
        let before = live();
        for round in 0..20 {
            for how in 0..4 {
                thread(g, "ends_early", ends_early, how);
            }
            assert_eq!(seen(&ENDS), (round + 1) * 7, "nothing runs after the end");
        }
        assert_eq!(live(), before, "no game memory is left behind");
    });
}

/// Argument: a list with an SRW lock, a semaphore, a counter and a thread-local slot.
unsafe extern "C-unwind" fn takes_locks(ctx: *mut GuestCtx) {
    // SAFETY: a game function's own registers.
    let list = unsafe { (*ctx).rcx };
    let g = Game(ctx);
    let me = g.call("GetCurrentThreadId", &[]);
    g.call("TlsSetValue", &[word(list + 24), me]);
    for _ in 0..200 {
        assert_eq!(g.call("WaitForSingleObject", &[word(list + 8), 20_000]), 0);
        g.call("AcquireSRWLockShared", &[list]);
        g.call("Sleep", &[0]);
        g.call("ReleaseSRWLockShared", &[list]);
        g.call("AcquireSRWLockExclusive", &[list]);
        let count = word(list + 16);
        g.call("Sleep", &[0]);
        put(list + 16, count + 1);
        g.call("ReleaseSRWLockExclusive", &[list]);
        g.call("ReleaseSemaphore", &[word(list + 8), 1, 0]);
    }
    assert_eq!(g.call("TlsGetValue", &[word(list + 24)]), me);
    // SAFETY: as above.
    unsafe { finish(ctx, 0u32) }
}
#[test]
fn slim_locks_semaphores_and_thread_slots() {
    game(|g| {
        let list = g.call("calloc", &[8, 8]);
        g.call("InitializeSRWLock", &[list]);
        put(list + 8, g.call("CreateSemaphoreA", &[0, 3, 3, 0]));
        put(list + 24, g.call("TlsAlloc", &[]));
        let handles: Vec<u64> = (0..4)
            .map(|_| {
                g.call(
                    "CreateThread",
                    &[0, 0, address("takes_locks", takes_locks), list, 0, 0],
                )
            })
            .collect();
        for (i, &handle) in handles.iter().enumerate() {
            put(list + 32 + 8 * i as u64, handle);
        }
        assert_eq!(
            g.call("WaitForMultipleObjects", &[4, list + 32, 1, 20_000]),
            0
        );
        assert_eq!((word(list), word(list + 16)), (0, 800));
        // What a held lock allows. The upper bits of a BOOLEAN's register may hold anything.
        let test = |name: &str| g.call(name, &[list]) as u8;
        assert_eq!([(); 2].map(|()| test("TryAcquireSRWLockShared")), [1, 1]);
        assert_eq!((test("TryAcquireSRWLockExclusive"), word(list)), (0, 0x21));
        for _ in 0..2 {
            g.call("ReleaseSRWLockShared", &[list]);
        }
        assert_eq!((test("TryAcquireSRWLockExclusive"), word(list)), (1, 1));
        assert_eq!(test("TryAcquireSRWLockShared"), 0);
        g.call("ReleaseSRWLockExclusive", &[list]);
        assert_eq!(word(list), 0);
    });
}

// --- sound ---

static PASSES: AtomicU32 = AtomicU32::new(0);
static SOUND_CLASS_KEPT: AtomicU32 = AtomicU32::new(0);
static PERIOD: AtomicU64 = AtomicU64::new(0);
/// The game's code on the mixer's thread, 100 times a second. It does all that could take the class away.
unsafe extern "C-unwind" fn pass_starts(ctx: *mut GuestCtx) {
    let g = Game(ctx);
    let before = real_time_period();
    hn_turn::adopt_thread();
    g.call("Sleep", &[0]);
    g.call("SwitchToThread", &[]);
    let me = g.call("GetCurrentThread", &[]);
    assert_eq!(g.call("SetThreadPriority", &[me, 2]), 1);
    TURNS.give_way();
    let after = real_time_period();
    let kept = before.is_some() && before == after && counts_as_intel();
    PERIOD.store(after.unwrap_or(0).into(), SeqCst);
    SOUND_CLASS_KEPT.fetch_add(kept.into(), SeqCst);
    PASSES.fetch_add(1, SeqCst);
    // SAFETY: a game function's own registers.
    unsafe { finish(ctx, ()) }
}
unsafe extern "C-unwind" fn nothing(ctx: *mut GuestCtx) {
    // SAFETY: as above.
    unsafe { finish(ctx, ()) }
}
#[test]
fn the_real_mixer_keeps_its_class_for_sound() {
    game(|g| {
        // Muted, always: no test opens a sound device.
        hn_audio::XAudioHost::new(hn_audio::AudioServices {
            turns: &TURNS,
            images: &hn_image::Loader,
            windows: &Windows,
        })
        .install(hn_audio::output_from_args(["--mute"]))
        .expect("installed");
        let out = g.call("calloc", &[8, 8]);
        // By number, as Halo 3 imports it.
        let create = import(g, "XAudio2_9Redist.dll", "#1");
        assert_eq!(g.call_at(create, &[out, 0, 1]) as u32, 0);
        let engine = word(out);
        let callback = out + 8;
        put(callback, out + 16);
        for (slot, call) in [
            ("pass_starts", pass_starts as hn_abi::GuestFn),
            ("n1", nothing),
            ("n2", nothing),
        ]
        .into_iter()
        .enumerate()
        {
            put(out + 16 + 8 * slot as u64, address(call.0, call.1));
        }
        assert_eq!(g.method(engine, 3, &[callback]), 0, "RegisterForCallbacks");
        assert_eq!(
            g.method(engine, 7, &[out + 48, 2, 48_000, 0, 0, 0, 0]),
            0,
            "CreateMasteringVoice"
        );
        g.call("Sleep", &[500]);
        g.method(engine, 4, &[callback]);
        let (passes, kept) = (seen(&PASSES), seen(&SOUND_CLASS_KEPT));
        println!("{passes} passes, {kept} with the class for sound, period {PERIOD:?} ticks");
        assert!(passes >= 30 && kept == passes, "{kept} of {passes}");
        g.method(engine, 2, &[]); // Release
        // X3DAudio by number too.
        // SAFETY: the running thread's registers.
        unsafe { (*g.0).xmm[1] = Xmm::from_f32(343.0) };
        import(g, "XAudio2_9Redist.dll", "#5");
        let start = import(g, "XAudio2_9Redist.dll", "#6");
        assert_eq!(g.call_at(start, &[3, 0, out + 48]) as u32, 0);
        assert_ne!(word(out + 48), 0);
    });
}

// --- network ---

#[test]
fn there_is_no_network() {
    game(|g| {
        let start = import(g, "WS2_32.dll", "#115");
        assert_eq!(g.call_at(start, &[0x202, g.call("malloc", &[408])]), 0);
        let error = import(g, "WS2_32.dll", "#111");
        let socket = import(g, "WS2_32.dll", "#23");
        assert_eq!(
            (g.call_at(socket, &[2, 1, 6]), g.call_at(error, &[])),
            (NONE, 10050)
        );
        for (name, wanted) in [("connect", 10038), ("send", 10038), ("getaddrinfo", 11001)] {
            assert_ne!(g.call(name, &[1, 2, 3, 4]) as u32, 0, "{name}");
            assert_eq!(g.call_at(error, &[]), wanted, "{name}");
        }
    });
}
