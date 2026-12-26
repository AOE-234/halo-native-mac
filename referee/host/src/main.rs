//! One self-contained, local Halo match. No online matchmaking or user accounts.
use halo_wire::{Link, key::PHASE};
use options::Settings;
use session::{Game, Monitor};
use std::{
    ffi::{CString, c_void},
    sync::{
        OnceLock,
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Relaxed, Release},
        },
    },
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Media::{timeBeginPeriod, timeEndPeriod},
        System::{
            Com::*,
            Diagnostics::Debug::*,
            Environment::{SetCurrentDirectoryW, SetEnvironmentVariableW},
            LibraryLoader::*,
            Threading::*,
        },
    },
    core::{PCSTR, w},
};
type Ptr = *mut c_void;
const LOCAL: u64 = 0x0009_0000_0000_0100;
const MCH: u64 = 0x434f_5543_4800_0001;
static START: OnceLock<Instant> = OnceLock::new();
static GAME: OnceLock<Game> = OnceLock::new();
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static MENU_PRESSED: AtomicBool = AtomicBool::new(false);
fn now_ms() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}
fn game() -> &'static Game {
    GAME.get().expect("Active match")
}
macro_rules! note{($($arg:tt)*)=>{{
    use std::io::Write as _;
    let _=writeln!(std::io::stderr().lock(),"[{:10.3}] {}",crate::now_ms()*0.001,format_args!($($arg)*));
}}}
macro_rules! fail {($code:expr, $($arg:tt)*)=>{{
    note!("ERROR {}",format_args!($($arg)*));
    std::process::exit($code)
}}}
mod arrival;
mod callbacks;
mod capture;
mod controller_map;
mod coop;
mod engine;
mod fonts;
mod neighbours;
mod options;
mod reference;
mod samples;
mod screen;
mod session;

unsafe extern "system" fn fault(info: *const EXCEPTION_POINTERS) -> i32 {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if info.is_null() || BUSY.swap(true, Relaxed) {
        return EXCEPTION_EXECUTE_HANDLER;
    }
    unsafe {
        let record = &*(*info).ExceptionRecord;
        let ip = (*(*info).ContextRecord).Rip as usize;
        let mut image = HMODULE::default();
        let mut name = [0u8; 260];
        let _ = GetModuleHandleExA(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCSTR(ip as _),
            &mut image,
        );
        let len = if !image.is_invalid() {
            GetModuleFileNameA(Some(image), &mut name) as usize
        } else {
            0
        };
        let (stage, state, frames) = GAME
            .get()
            .map(|g| {
                (
                    g.stage.load(Relaxed),
                    g.state.load(Relaxed),
                    g.frames.load(Relaxed),
                )
            })
            .unwrap_or((-1, -1, 0));
        note!(
            "ERROR engine fault {:08x} in {} + {:x}, loading stage {stage}, state {state}, frames {frames}",
            record.ExceptionCode.0 as u32,
            String::from_utf8_lossy(&name[..len]),
            ip.wrapping_sub(image.0 as usize)
        );
        let _ = TerminateProcess(GetCurrentProcess(), 48);
    }
    EXCEPTION_EXECUTE_HANDLER
}
fn init(s: &Settings) {
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        SetUnhandledExceptionFilter(Some(fault));
        if s.title == "halo2" {
            let _ = SetEnvironmentVariableW(w!("HALO_LEGACY_CLASS"), w!("1"));
        }
        if !SetCurrentDirectoryW(w!("G:\\")).as_bool() {
            fail!(4, "Game folder unavailable")
        }
        let _ = SetDllDirectoryW(w!("G:\\MCC\\Binaries\\Win64"));
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        timeBeginPeriod(1);
    }
}
fn load(s: &Settings) -> HMODULE {
    let id = &s.title;
    let path = format!(r"G:\{id}\{id}.dll");
    if !s.verify(&path).unwrap_or(false) {
        fail!(
            42,
            "Unexpected or missing game version, expected 1.3528.0.0"
        )
    }
    let name = CString::new(path).unwrap();
    let module = unsafe {
        LoadLibraryExA(
            PCSTR(name.as_ptr().cast()),
            None,
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    }
    .unwrap_or_else(|e| fail!(5, "Loading {id} ({e})"));
    if s.catalog {
        return module;
    }
    coop::prepare(s, module);
    unsafe {
        if id == "halo2" {
            if LoadLibraryW(w!("G:\\halo2\\mss64.dll")).is_err() {
                fail!(5, "Missing Miles Sound System")
            }
            if s.mode == 1 {
                if LoadLibraryW(w!("G:\\MCC\\Binaries\\Win64\\bink2w64.dll")).is_err() {
                    fail!(5, "Missing local Bink runtime")
                }
                let _ = SetDllDirectoryW(w!("G:\\"));
            }
            note!("Miles audio module loaded");
        }
        let audio = LoadLibraryW(w!("G:\\MCC\\Binaries\\Win64\\xaudio2_9redist.dll")).is_ok();
        note!("Audio module {}", audio as u8);
    }
    module
}
fn main() {
    let _ = now_ms();
    note!("Rust match host {}", std::env::consts::ARCH);
    let s = Settings::parse(std::env::args().skip(1)).unwrap_or_else(|e| fail!(3, "{e}"));
    let link = if s.token == 0 {
        None
    } else {
        let link = Link::attach(r"C:\Couch\pads.dat", s.token, s.seats)
            .unwrap_or_else(|e| fail!(9, "Cannot open the local controller link ({e})"));
        note!("Controller link ready, {} seats", s.seats);
        Some(link)
    };
    note!(
        "Starting {} mode={} map={} seats={}",
        s.title,
        s.mode,
        s.map,
        s.seats
    );
    init(&s);
    if s.catalog {
        if let Err(e) = engine::catalog(load(&s), &s) {
            fail!(40, "Catalog export ({e})")
        }
        return;
    }
    let screen =
        screen::Display::new(&s).unwrap_or_else(|e| fail!(22, "Direct3D 11 unavailable ({e})"));
    if GAME.set(Game::new(s, screen, link)).is_err() {
        fail!(6, "Already running")
    }
    let g = game();
    let s = &g.s;
    g.screen.limit(s);
    let module = load(s);
    reference::install(module, s);
    if s.draws {
        capture::install(&g.screen.dev, &g.screen.ctx)
    }
    let host = callbacks::install();
    let (engine, thread) = engine::start(module, host);
    g.status(PHASE, 1);
    if s.title == "halo1" {
        engine.send(14)
    }
    // The first worker in Halo 2 co-op only starts its second renderer.
    // The exit notification, not that worker, determines when play ends.
    let separate = s.title == "halo2" && s.mode == 1;
    let mut monitor = Monitor::new();
    let run = now_ms();
    let mut closing = None;
    let deadline = run + 1000.0 * f64::from(s.seconds);
    if s.proof && s.seconds > 0 {
        g.proof.store((deadline - 750.0) as u64, Release)
    }
    while unsafe { WaitForSingleObject(thread, 5) } == WAIT_TIMEOUT
        || (separate && g.reason.load(Acquire) < 0)
    {
        if separate {
            unsafe { Sleep(3) }
        }
        screen::pump();
        if closing.is_none() {
            monitor.update(g, engine)
        }
        if closing.is_none() && (SHUTDOWN.load(Acquire) || (s.seconds > 0 && now_ms() >= deadline))
        {
            note!("Ending match");
            closing = Some(now_ms());
            g.status(PHASE, 2);
            if !s.background {
                g.screen.hide()
            }
            if monitor.paused {
                engine.send(1)
            }
            engine.send(13);
        }
        if closing.is_some_and(|start| {
            now_ms() - start
                > if !s.record.is_empty() {
                    6000.0
                } else if matches!(s.mode, 1 | 2) {
                    3500.0
                } else {
                    850.0
                }
        }) {
            break;
        }
    }
    if closing.is_some() && (separate || unsafe { WaitForSingleObject(thread, 0) } == WAIT_TIMEOUT)
    {
        g.retire.store(true, Release);
        let end = now_ms() + 800.0;
        while !g.retired.load(Acquire) && now_ms() < end {
            screen::pump();
            unsafe { Sleep(2) }
        }
    }
    let mut code = 0;
    let _ = unsafe { GetExitCodeThread(thread, &mut code) };
    let active = code == STILL_ACTIVE.0 as u32;
    if active {
        note!("Closing the standalone match with its engine still loaded")
    } else {
        note!("Engine thread ended, code {code}")
    }
    g.report();
    reference::finish();
    neighbours::finish();
    if s.draws {
        capture::finish();
        samples::finish();
    }
    unsafe {
        timeEndPeriod(1);
    }
    g.status(PHASE, 3);
    let result = if g.reason.load(Acquire) > 0 || (closing.is_none() && g.frames.load(Acquire) == 0)
    {
        8
    } else if closing.is_none() && active {
        7
    } else {
        0
    };
    // MCC can continue presenting its scorecard after a leave. The independent
    // host has closed all saves and holds no other sessions at this point.
    unsafe {
        if active || separate {
            let _ = TerminateProcess(GetCurrentProcess(), result);
        }
        ExitProcess(result);
    }
}
