//! No original files or installed game. The artificial game and player roots
//! are siblings so a denied copy tests the real write boundary.
use hn_abi::{
    GuestCtx, ImageLoader, TurnScheduler, Win32Host, call_guest, memory::MemoryRange,
    set_thread_environment,
};
use hn_image::Loader;
use hn_turn::Turns;
use hn_win32::{Setup, Windows, user32};
use std::{fs, path::PathBuf};
static TURNS: Turns = Turns::new();

#[test]
fn guest_calls() {
    let base = std::env::var_os("HN_CE_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("ce-profile-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let game = dir.join("game");
    let user = dir.join("user");
    fs::create_dir(&game).unwrap();
    fs::write(game.join("file.bin"), b"game data").unwrap();
    hn_win32::provide(&hn_h1::imports::functions(&[]));
    hn_win32::install(Setup {
        turns: &TURNS,
        name: "Halo".into(),
        game_folder: game.clone(),
        user_folder: user.clone(),
        command_line: "halo.exe -test".into(),
        module_paths: vec![],
        mapped: vec![],
    })
    .unwrap();
    hn_turn::adopt_thread();
    TURNS.enter();
    let mut stack = vec![0u128; 16384];
    let range = stack.as_mut_ptr_range();
    let env = Loader
        .create_thread_environment(MemoryRange {
            address: range.start as u64,
            size: 262144,
        })
        .unwrap();
    let mut ctx = GuestCtx {
        rsp: range.end as u64,
        gs_base: env.as_ptr() as u64,
        ..Default::default()
    };
    unsafe { set_thread_environment(env.as_ptr()) };
    let ptr = &raw mut ctx;
    let call = |name: &str, args: &[u64]| {
        let f = [
            "kernel32.dll",
            "user32.dll",
            "ucrtbase",
            "winmm.dll",
            "gdi32.dll",
            "msacm32.dll",
            "advapi32.dll",
            "d3dcompiler_47.dll",
        ]
        .iter()
        .find_map(|d| Windows.function(d, name))
        .expect(name);
        assert!(f.finished, "{name}");
        unsafe { call_guest(ptr, f.call, args) }
    };
    if let Some(root) = std::env::var_os("HN_CE_INVENTORY") {
        shader_calls(&call, ptr, PathBuf::from(root));
    }
    a_variant_that_is_not_there(&call);
    let original = c"C:\\Halo\\file.bin".as_ptr() as u64;
    let private = c"C:\\Users\\Player\\Documents\\copy.bin".as_ptr() as u64;
    assert_eq!(call("CopyFileA", &[original, private, 1]), 1);
    assert_eq!(call("CopyFileA", &[private, original, 0]), 0);
    assert_eq!(call("GetLastError", &[]), 5);
    assert_eq!(fs::read(game.join("file.bin")).unwrap(), b"game data");
    let h = call(
        "CreateFileA",
        &[private, 0x80000000, 1, 0, 3, 0x40000000, 0],
    );
    assert_ne!(h, u64::MAX);
    let mut data = [0u8; 4];
    let mut ov = [0u64, 0, 5, 0];
    let mut done = 0u32;
    assert_eq!(
        call(
            "ReadFile",
            &[h, data.as_mut_ptr() as u64, 4, 0, ov.as_mut_ptr() as u64]
        ),
        1
    );
    assert_eq!(
        call(
            "GetOverlappedResult",
            &[h, ov.as_ptr() as u64, &raw mut done as u64, 0]
        ),
        1
    );
    assert_eq!((data, done), (*b"data", 4));
    assert_eq!(call("CancelIo", &[h]), 1);
    assert_eq!(call("CloseHandle", &[h]), 1);
    let f = call("fopen", &[private, c"rb".as_ptr() as u64]);
    assert_ne!(f, 0);
    let fd = call("_fileno", &[f]);
    let mut stat = [0u32; 12];
    assert_eq!(call("_fstat64i32", &[fd, stat.as_mut_ptr() as u64]), 0);
    assert_eq!(stat[5], 9);
    assert_eq!(call("_fseeki64", &[f, 1, 0]), 0);
    assert_eq!(call("fgetwc", &[f]), 0x6d61);
    assert_eq!(call("_ftelli64", &[f]), 3);
    assert_eq!(call("_fseeki64", &[f, 0, 0]), 0);
    let mut left = [0u8; 5];
    let mut right = [0u8; 5];
    let argv = [left.as_mut_ptr() as u64, right.as_mut_ptr() as u64];
    assert_eq!(
        call(
            "__stdio_common_vfscanf",
            &[0, f, c"%4s %4s".as_ptr() as u64, 0, argv.as_ptr() as u64]
        ),
        2
    );
    assert_eq!(&left, b"game\0");
    assert_eq!(&right, b"data\0");
    assert_eq!(call("_ftelli64", &[f]), 9);
    assert_eq!(call("fclose", &[f]), 0);
    assert_eq!(
        call("_fstat64i32", &[fd, stat.as_mut_ptr() as u64]) as i32,
        -1
    );
    // What Bink looks for when it opens the sound of a film.
    let library = call("LoadLibraryA", &[c"xaudio2_8.dll".as_ptr() as u64]);
    assert_ne!(library, 0);
    let name = c"XAudio2Create".as_ptr() as u64;
    assert_ne!(call("GetProcAddress", &[library, name]), 0);
    let timer = call("CreateWaitableTimerA", &[0, 0, 0]);
    assert_ne!(timer, 0);
    let delay = -10_000i64;
    assert_eq!(
        call(
            "SetWaitableTimer",
            &[timer, &raw const delay as u64, 0, 0, 0, 0]
        ),
        1
    );
    assert_eq!(call("WaitForSingleObject", &[timer, 1000]), 0);
    assert_eq!(call("WaitForSingleObject", &[timer, 0]), 258);
    // Again and again, as FMOD's feeder thread is woken: first after 1 ms, then every 10 ms.
    let begin = std::time::Instant::now();
    assert_eq!(
        call(
            "SetWaitableTimer",
            &[timer, &raw const delay as u64, 10, 0, 0, 0]
        ),
        1
    );
    for _ in 0..5 {
        assert_eq!(call("WaitForSingleObject", &[timer, 1000]), 0);
    }
    assert!(begin.elapsed() >= std::time::Duration::from_millis(35));
    assert_eq!(call("CloseHandle", &[timer]), 1);
    its_clocks_stand_still_with_the_others(&call);
    let source = [1u16, 1, 8000, 0, 8000, 0, 1, 8, 0];
    let mut dest = [1u16, 0, 0, 0, 0, 0, 0, 0, 0];
    let (a, b) = (source.as_ptr() as u64, dest.as_mut_ptr() as u64);
    assert_eq!(call("acmFormatSuggest", &[0, a, b, 18, 0x10000]), 0);
    assert_eq!(dest, [1, 1, 8000, 0, 16000, 0, 2, 16, 0]);
    let mut acm = 0u64;
    assert_eq!(
        call("acmStreamOpen", &[&raw mut acm as u64, 0, a, b, 0, 0, 0, 4]),
        0
    );
    let data = [0u8, 128, 255];
    let mut pcm = [0i16; 3];
    let mut hdr = [0u64; 16];
    hdr[0] = 124;
    hdr[2] = data.as_ptr() as u64;
    hdr[3] = 3;
    hdr[5] = pcm.as_mut_ptr() as u64;
    hdr[6] = 6;
    let addr = hdr.as_mut_ptr() as u64;
    assert_eq!(call("acmStreamPrepareHeader", &[acm, addr, 0]), 0);
    assert_eq!(call("acmStreamConvert", &[acm, addr, 4]), 0);
    assert_eq!(pcm, [-32768, 0, 32512]);
    assert_eq!((hdr[3] >> 32, hdr[6] >> 32), (3, 6));
    assert_eq!(call("acmStreamUnprepareHeader", &[acm, addr, 0]), 0);
    assert_eq!(call("acmStreamClose", &[acm, 0]), 0);
    let mut acl = [0u32; 8];
    let sid = [1u8, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    let addr = acl.as_mut_ptr() as u64;
    assert_eq!(call("InitializeAcl", &[addr, 32, 2]), 1);
    assert_eq!(
        call(
            "AddAccessAllowedAce",
            &[addr, 2, 0x123, sid.as_ptr() as u64]
        ),
        1
    );
    assert_eq!(acl[1], 1);
    assert_eq!(
        call(
            "AddAccessAllowedAce",
            &[addr, 2, 0x123, sid.as_ptr() as u64]
        ),
        0
    );
    assert_eq!(call("GetLastError", &[]), 1344);
    let mut msg = [0u64; 6];
    assert_eq!(call("PostMessageA", &[0, 0x401, 12, 34]), 1);
    assert_eq!(call("MsgWaitForMultipleObjects", &[0, 0, 0, 0, 0x4ff]), 0);
    assert_eq!(
        call("PeekMessageA", &[msg.as_mut_ptr() as u64, 0, 0, 0, 1]),
        1
    );
    assert_eq!(&msg[..4], &[0, 0x401, 12, 34]);
    assert_eq!(call("MsgWaitForMultipleObjects", &[0, 0, 0, 0, 0x4ff]), 258);
    let mask = call("SetThreadAffinityMask", &[u64::MAX - 1, 1]);
    assert_ne!(mask, 0);
    assert_eq!(call("SetThreadAffinityMask", &[u64::MAX - 1, mask]), 1);
    assert_ne!(call("GetUserDefaultLCID", &[]), 0);
    assert_ne!(call("GetStockObject", &[4]), 0);
    let mut bmp = [0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (off, val) in [
        (2, 58u32),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 0x180001),
        (54, 0x123456),
    ] {
        bmp[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }
    fs::write(game.join("sample.bmp"), bmp).unwrap();
    let bm = call(
        "LoadImageA",
        &[0, c"C:\\Halo\\sample.bmp".as_ptr() as u64, 0, 0, 0, 0x2010],
    );
    assert_ne!(bm, 0);
    let dc = call("CreateCompatibleDC", &[0]);
    assert_ne!(dc, 0);
    let old = call("SelectObject", &[dc, bm]);
    assert_ne!(old, 0);
    assert_eq!(call("GetPixel", &[dc, 0, 0]), 0x563412);
    assert_eq!(call("SelectObject", &[dc, old]), bm);
    assert_eq!(call("DeleteObject", &[bm]), 1);
    assert_eq!(call("DeleteDC", &[dc]), 1);
    fs::remove_file(game.join("sample.bmp")).unwrap();
    user32::set_window(Some(user32::Window {
        width: 1920,
        height: 1080,
        visible: true,
        focused: true,
        pointer: (0, 0),
    }));
    for (i, v) in [(0, 1920), (1, 1080), (23, 0), (87, 0), (0x1000, 0)] {
        assert_eq!(call("GetSystemMetrics", &[i]), v)
    }
    let mut mode = [0u32; 39];
    mode[9] = 156;
    assert_eq!(
        call(
            "EnumDisplaySettingsA",
            &[0, u32::MAX as u64, mode.as_mut_ptr() as u64]
        ),
        1
    );
    assert_eq!(&mode[26..29], &[32, 1920, 1080]);
    let mut sticky = [8u32, 0];
    assert_eq!(
        call(
            "SystemParametersInfoA",
            &[0x3a, 8, sticky.as_mut_ptr() as u64, 0]
        ),
        1
    );
    assert_eq!(sticky, [8, 0]);
    unsafe {
        set_thread_environment(std::ptr::null_mut());
        Loader.free_thread_environment(env)
    }
    TURNS.leave();
    fs::remove_file(game.join("file.bin")).unwrap();
    fs::remove_file(user.join("home/Documents/copy.bin")).unwrap();
    for p in [
        "home/Documents",
        "home/AppData/Local/Temp",
        "home/AppData/Local",
        "home/AppData/LocalLow",
        "home/AppData/Roaming",
        "home/AppData",
        "home",
        "c/ProgramData",
        "c",
    ] {
        fs::remove_dir(user.join(p)).unwrap()
    }
    for path in [user, game, dir] {
        fs::remove_dir(path).unwrap()
    }
}

fn shader_calls(call: &impl Fn(&str, &[u64]) -> u64, ctx: *mut GuestCtx, inventory: PathBuf) {
    use hn_shaders::{
        bytes::Reader,
        reflect::reflect,
        texts::{Request, TextShaders},
    };
    let method = |p: u64, slot: usize, args: &[u64]| {
        assert_ne!(p, 0);
        let args = [&[p], args].concat();
        unsafe {
            let v = (p as *const *const u64).read();
            hn_abi::hooks::call_guest_at(ctx, v.add(slot).read(), &args)
        }
    };
    let root = PathBuf::from(std::env::var_os("HN_CE_OUTPUT").unwrap());
    let data = fs::read(root.parent().unwrap().join("h1-archive-starter/texts.bin")).unwrap();
    hn_h1::imports::shaders::configure(&data).unwrap();
    let texts = TextShaders::read(&data).unwrap();
    let inv: serde_json::Value = serde_json::from_slice(&fs::read(&inventory).unwrap()).unwrap();
    let rows = inv["compile_routes"]["halo1"]["fixed_texts"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 9);
    for row in rows {
        let source = fs::read(
            inventory
                .parent()
                .unwrap()
                .join("hlsl")
                .join(format!("{}.hlsl", row["at"].as_str().unwrap())),
        )
        .unwrap();
        let mut obj = 0u64;
        let mut errors = u64::MAX;
        let hr = call(
            "D3DCompile",
            &[
                source.as_ptr() as u64,
                source.len() as u64,
                0,
                0,
                0,
                c"main".as_ptr() as u64,
                c"vs_5_0".as_ptr() as u64,
                0x1000,
                0,
                &raw mut obj as u64,
                &raw mut errors as u64,
            ],
        );
        assert_eq!((hr, errors), (0, 0));
        let expected = texts.find(&Request::plain(&source, "vs_5_0")).unwrap();
        let n = method(obj, 4, &[]) as usize;
        assert_eq!(n, expected.len());
        let data = method(obj, 3, &[]);
        assert_ne!(data, 0);
        assert_eq!(
            unsafe { std::slice::from_raw_parts(data as *const u8, n) },
            expected
        );
        assert_eq!(method(obj, 2, &[]), 0);
    }
    let raw = fs::read(root.join("shaders.pack")).unwrap();
    let mut reader = Reader::new(&raw);
    let mut tested = 0;
    while reader.end().is_err() {
        let code = reader.bytes().unwrap();
        let Ok(r) = reflect(code) else { continue };
        if r.bindings.is_empty() || r.inputs.is_empty() || r.outputs.is_empty() {
            continue;
        }
        let iid = [0x8d536ca1u32, 0x49560cca, 0x697837a8, 0x84557563];
        let mut obj = 0u64;
        assert_eq!(
            call(
                "D3DReflect",
                &[
                    code.as_ptr() as u64,
                    code.len() as u64,
                    iid.as_ptr() as u64,
                    &raw mut obj as u64
                ]
            ),
            0
        );
        let mut desc = [0u32; 41];
        desc[40] = u32::MAX;
        assert_eq!(method(obj, 3, &[desc.as_mut_ptr() as u64]), 0);
        assert_eq!(desc[40], u32::MAX);
        assert_eq!(
            &desc[6..9],
            &[
                r.bindings.len() as u32,
                r.inputs.len() as u32,
                r.outputs.len() as u32
            ]
        );
        for (slot, expected) in [
            (6, &r.bindings[0].name),
            (7, &r.inputs[0].semantic),
            (8, &r.outputs[0].semantic),
        ] {
            let mut record = [0u64; 6];
            record[5] = u64::MAX;
            assert_eq!(method(obj, slot, &[0, record.as_mut_ptr() as u64]), 0);
            assert_eq!(record[5], u64::MAX);
            assert_ne!(record[0], 0);
            assert_eq!(
                unsafe { std::ffi::CStr::from_ptr(record[0] as *const i8) }.to_bytes(),
                expected.as_bytes()
            );
        }
        assert_eq!(method(obj, 2, &[]), 0);
        tested += 1;
        if tested == 16 {
            break;
        }
    }
    assert_eq!(tested, 16);
    println!("9 CE fixed texts through D3DCompile, {tested} CE shaders through D3DReflect");
}

/// An Anniversary shader that nobody compiled ahead: with a match that goes on, CE hears what Windows says of a text that
/// does not compile, and gets nothing.
fn a_variant_that_is_not_there(call: &dyn Fn(&str, &[u64]) -> u64) {
    use hn_shaders::texts::{Request, TextShaders};
    static ASKED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(vec![]);
    // Nine made-up probes, unless the game's own are there already.
    let mut texts = TextShaders::default();
    for n in 0..9u8 {
        let code = [1u32 << 16 | 0x50, 2].map(u32::to_le_bytes).concat();
        let shader = hn_shaders::dxbc::container(&[(*b"SHEX", &code)]);
        texts.add(&Request::plain(&[n], "vs_5_0"), shader).unwrap();
    }
    let _ = hn_h1::imports::shaders::configure(&texts.write());
    let set = hn_h1::imports::shaders::OTHERWISE.set(|request, source, macros| {
        let source = String::from_utf8_lossy(source).into_owned();
        let what = format!("{} {} {}", request.entry, request.profile, macros.join(" "));
        ASKED.lock().unwrap().push((source, what));
        None
    });
    assert!(set.is_ok());
    let source = b"float4 glt;";
    let one = c"1".as_ptr() as u64;
    let defines = [
        [c"GLT_FOG".as_ptr() as u64, one],
        [c"GLT_PARALLAX_SHADOW".as_ptr() as u64, one],
        [0, 0],
    ];
    let (mut out, mut errors) = (u64::MAX, u64::MAX);
    let args = [
        source.as_ptr() as u64,
        source.len() as u64,
        0,
        defines.as_ptr() as u64,
        1,
        c"glt".as_ptr() as u64,
        c"ps_5_0".as_ptr() as u64,
        0x1002,
        0,
        &raw mut out as u64,
        &raw mut errors as u64,
    ];
    let answer = call("D3DCompile", &args) as u32;
    assert_eq!((answer, out, errors), (0x8000_4005, 0, 0));
    let asked = ASKED.lock().unwrap();
    let wanted = "glt ps_5_0 GLT_FOG GLT_PARALLAX_SHADOW";
    assert_eq!(*asked, [("float4 glt;".to_string(), wanted.to_string())]);
}

/// A match that was loaded ahead waits, maybe for minutes. None of the time may show when it goes on: no timer is over
/// at once, and no message is old.
fn its_clocks_stand_still_with_the_others(call: &impl Fn(&str, &[u64]) -> u64) {
    let mut message = [0u64; 6];
    let message = message.as_mut_ptr();
    let peek = || call("PeekMessageA", &[message as u64, 0, 0x113, 0x113, 1]);
    let timer = call("CreateWaitableTimerA", &[0, 0, 0]);
    // 30 ms.
    let due = -300_000i64;
    let due = &raw const due as u64;
    assert_eq!(call("SetWaitableTimer", &[timer, due, 0, 0, 0, 0]), 1);
    let id = call("SetTimer", &[0, 0, 30, 0]);
    hn_win32::stand_still(true);
    let before = call("GetTickCount64", &[]);
    std::thread::sleep(std::time::Duration::from_millis(120));
    assert_eq!(call("GetTickCount64", &[]), before);
    let over = || (call("WaitForSingleObject", &[timer, 0]), peek());
    assert_eq!(over(), (258, 0), "it stands");
    hn_win32::stand_still(false);
    assert_eq!(over(), (258, 0), "the wait was counted");
    assert_eq!(call("WaitForSingleObject", &[timer, 1000]), 0);
    assert_eq!(call("MsgWaitForMultipleObjects", &[0, 0, 0, 1000, 16]), 0);
    assert_eq!(peek(), 1);
    // SAFETY: `MSG`, whose time comes after four fields of eight bytes.
    let sent = unsafe { message.add(4).read() } as u32;
    let now = call("GetTickCount64", &[]) as u32;
    assert!((before as u32..=now).contains(&sent) && now - before as u32 >= 25);
    assert_eq!(call("KillTimer", &[0, id]), 1);
    assert_eq!(call("CloseHandle", &[timer]), 1);
}
